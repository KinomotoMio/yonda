#!/bin/bash
# Run against the finished release ZIPs, without contacting GitHub or installing
# anything in the developer's home directory.
set -euo pipefail
cd "$(dirname "$0")/.."
export packages="$PWD/${1:?pass the release directory relative to the repository}"
test -f "$packages/install.sh"
expected_version=$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)
sandbox=$(mktemp -d)
finish() {
  touch "$sandbox/stop"
  # A build that was still writing sees that within this time.
  if [[ -e "$sandbox/building" ]]; then sleep 0.5; fi
  chflags -R nouchg "$sandbox" 2>/dev/null || true
  rm -rf "$sandbox"
}
trap finish EXIT
export sandbox HOME="$sandbox/home with spaces"
mkdir "$HOME" "$sandbox/stubs"
cat > "$sandbox/stubs/curl" <<'STUB'
#!/bin/bash
set -eu
while [[ "$1" != https://* ]]; do shift; done
test "$2" = -o
if [[ -n "${corrupt:-}" ]]; then
  echo corrupt > "$3"
else
  cp "$packages/${1##*/}" "$3"
fi
STUB
# Every command that changes what is on the disk can be the last thing the installer
# gets to: it is killed right before the one with the number in $kill_at.
cat > "$sandbox/stubs/mv" <<'STUB'
#!/bin/bash
if [[ -n "${kill_at:-}" ]]; then
  step=$(($(cat "$sandbox/step") + 1))
  echo "$step" > "$sandbox/step"
  if [[ "$step" == "$kill_at" ]]; then
    exec 9>&-
    kill -KILL "$PPID"
    exit 1
  fi
fi
exec "/bin/${0##*/}" "$@"
STUB
for name in ln rm rmdir unlink; do cp "$sandbox/stubs/mv" "$sandbox/stubs/$name"; done
# A build that unpacks the finished product, or one that does not end when it should.
cat > "$sandbox/stubs/make" <<'STUB'
#!/bin/bash
set -eu
if [[ -n "${endless:-}" ]]; then
  here=$PWD
  until [[ -e "$sandbox/stop" || ! -d "$sandbox/stubs" ]]; do
    mkdir -p "$here/build"
    echo more > "$here/build/$RANDOM" || true
    touch "$sandbox/building"
  done 2>/dev/null
  exit
fi
case "$1" in app) name=Yonda ;; cli) name=yonda-cli ;; esac
ditto -x -k "$packages/$name"-[0-9]*.zip build
STUB
printf '#!/bin/bash\n' > "$sandbox/stubs/cargo"
chmod +x "$sandbox"/stubs/*
export PATH="$sandbox/stubs:/usr/bin:/bin:/usr/sbin:/sbin"

die() { echo "Installer check failed: $*" >&2; exit 1; }
run() { bash "$packages/install.sh" "$@"; }
reject() {
  if run "$@"; then die "unexpected success of $*"; fi
}
# The message is part of what is checked: it is what tells the person what to do.
expect() {
  local wanted=$1 output status=0
  shift
  output=$("$@" 2>&1) || status=$?
  [[ "$output" == *"$wanted"* ]] || die "expected '$wanted' from $*, got: $output"
  return "$status"
}
refuse() {
  local wanted=$1
  shift
  if expect "$wanted" run "$@"; then die "unexpected success of $*"; fi
}
bin="$HOME/.local/bin"
installs="$HOME/.local/share/yonda/installs"

# Every file with its contents and every link with its target, in the home directory.
state() {
  (
    cd "$HOME"
    find . -type f ! -path "./${installs#"$HOME/"}/.lock" -print0 | sort -z | xargs -0 shasum
    find . -type l -print0 | sort -z | xargs -0 stat -f '%N -> %Y'
  )
}
keep() { rm -rf "$sandbox/$1"; cp -cR "$HOME" "$sandbox/$1"; }
restore() { rm -rf "$HOME"; cp -cR "$sandbox/$1" "$HOME"; }
# Settles what an earlier run left behind, without a component of its own to change.
recover() { run --cli --uninstall; }

# interrupt <kept home> <arguments>: kill it before each step in turn. The next run, of
# another component, has to find or make exactly the state before or the one after.
interrupt() {
  local from=$1 before after now last=0 step
  shift
  restore "$from"; before=$(state)
  run "$@" >/dev/null 2>&1 || die "$*"
  after=$(state)
  [[ "$before" != "$after" ]] || die "$* changed nothing"
  for ((step = 1; ; step++)); do
    restore "$from"
    echo 0 > "$sandbox/step"
    (kill_at=$step run "$@") >/dev/null 2>&1 || true
    if [[ "$(cat "$sandbox/step")" -lt "$step" ]]; then break; fi
    # Recovery can be killed as well.
    echo 0 > "$sandbox/step"
    (kill_at=$((step % 4 + 1)) recover) >/dev/null 2>&1 || true
    expect 'No managed cli installation' recover && die 'uninstalled a missing component'
    [[ ! -e "$installs/.work" ]] || die "$*, killed at step $step, left $installs/.work"
    now=$(state)
    if [[ "$now" == "$after" ]]; then last=1
    elif [[ "$now" != "$before" || "$last" == 1 ]]; then die "$*, killed at step $step, left: $now"
    fi
  done
  [[ "$last" == 1 && "$step" -gt 4 ]] || die "$* was not interrupted as intended"
  echo "Interrupted $* at $((step - 1)) steps, starting from: $from"
}

for kind in app host viewer cli; do
  run "--$kind"
  run "--$kind"
  case "$kind" in
    app) test -x "$HOME/Applications/Yonda.app/Contents/MacOS/Yonda" ;;
    viewer) test -x "$HOME/Applications/YondaViewer.app/Contents/MacOS/YondaViewer" ;;
    host) test -x "$bin/YondaHost" ;;
    cli) reject --host ;;
  esac
  corrupt=yes reject "--$kind"
  if [[ "$kind" != viewer ]]; then
    test "$("$bin/yonda" version)" = "$expected_version"
  fi
  run "--$kind" --uninstall
  test ! -e "$installs/$kind"
  test ! -e "$installs/.work"
  test -z "$(find "$HOME" -type l)"
done
echo manual > "$bin/yonda"
reject --app
test "$(cat "$bin/yonda")" = manual
reject --host --cli
reject --cli --uninstall --from-source
rm "$bin/yonda"

echo '== One at a time'
exec 8>"$installs/.lock"
lockf -s -t 0 8
refuse 'Another install is running.' --cli
exec 8>&-
printf '#!/bin/bash\nexit 64\n' > "$sandbox/stubs/lockf"
chmod +x "$sandbox/stubs/lockf"
refuse 'lockf ended with 64' --cli
rm "$sandbox/stubs/lockf"
mkdir "$installs/.stage"
refuse 'An earlier installer stopped halfway.' --cli
rmdir "$installs/.stage"

echo '== Old files that cannot be deleted'
run --cli
chflags uchg "$installs/cli/yonda"
output=$(run --cli --uninstall 2>&1) && die 'success with files left behind'
[[ "$output" == *"Could not delete $installs/.work. Delete it"* && "$output" != *'Removed cli'* ]] ||
  die "about files left behind it said: $output"
[[ ! -e "$installs/cli" && ! -L "$bin/yonda" ]] || die 'the command is still there'
refuse "Could not delete $installs/.work. Delete it" --cli
chflags nouchg "$installs/.work/old/yonda"
run --cli
expect 'Removed cli' run --cli --uninstall
[[ ! -e "$installs/.work" ]] || die "left $installs/.work"

echo '== Interrupted at any step'
rm -rf "$HOME"
mkdir "$HOME"
keep nothing
for kind in app host; do
  restore nothing
  run "--$kind" >/dev/null
  # Stands for an earlier version.
  echo earlier > "$installs/$kind/earlier"
  keep "earlier $kind"
  interrupt nothing "--$kind"
  interrupt "earlier $kind" "--$kind"
  interrupt "earlier $kind" "--$kind" --uninstall
done

echo '== From source'
restore nothing
run --app --from-source
test "$("$bin/yonda" version)" = "$expected_version"
run --app --uninstall
endless=yes bash "$packages/install.sh" --cli --from-source >/dev/null 2>&1 9>&- &
installer=$!
until [[ -e "$sandbox/building" ]]; do sleep 0.1; done
kill -KILL "$installer"
wait "$installer" 2>/dev/null || true
rm "$sandbox/building"
# The build is still writing.
run --cli
until [[ -e "$sandbox/building" ]]; do sleep 0.1; done
touch "$sandbox/stop"
sleep 0.5
run --cli --uninstall
test -z "$(find "$installs" -name '.build.*')"
echo 'Installer checks passed.'
