#!/bin/bash
# Run against the finished release ZIPs, without contacting GitHub or installing
# anything in the developer's home directory.
set -euo pipefail
cd "$(dirname "$0")/.."
export packages="$PWD/${1:?pass the release directory relative to the repository}"
expected_version=$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)
sandbox=$(mktemp -d)
holder=''
finish() {
  touch "$sandbox/stop"
  # A build that was still writing sees that within this time.
  if [[ -e "$sandbox/building" ]]; then sleep 0.5; fi
  chflags -R nouchg "$sandbox" 2>/dev/null || true
  if [[ -n "$holder" ]]; then kill "$holder" 2>/dev/null || true; fi
  rm -rf "$sandbox"
}
trap finish EXIT
export sandbox HOME="$sandbox/home with spaces"
# Stands in for /Applications, which is the only thing changed in the script.
export elsewhere="$sandbox/everyone's applications"
mkdir "$HOME" "$sandbox/stubs" "$sandbox/kept" "$elsewhere"
installer="$sandbox/install.sh"
sed 's|^  shared=/Applications$|  shared=$elsewhere|' "$packages/install.sh" > "$installer"
[[ "$(diff "$packages/install.sh" "$installer" | grep -c '^>')" == 1 ]] ||
  { echo 'The line with /Applications was not found in install.sh.' >&2; exit 1; }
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
# What a person does in the meantime.
eval "${meanwhile:-}"
STUB
# Every command that changes what is on the disk can be the last thing the installer
# gets to: it is killed right before the one with the number in $kill_at. With another
# signal, which it can answer, the command is still carried out.
cat > "$sandbox/stubs/mv" <<'STUB'
#!/bin/bash
if [[ -n "${kill_at:-}" ]]; then
  step=$(($(cat "$sandbox/step") + 1))
  echo "$step" > "$sandbox/step"
  if [[ "$step" == "$kill_at" ]]; then
    if [[ -n "${signal:-}" ]]; then
      kill "-$signal" "$PPID"
    else
      # The lock would be held until this has ended too.
      exec 9>&-
      kill -KILL "$PPID"
      exit 1
    fi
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
cc -x c -o "$sandbox/hold" - <<'PROGRAM'
#include <fcntl.h>
#include <stdio.h>
#include <sys/mman.h>
#include <unistd.h>
int main(int count, char **words) {
  if (count > 1 && *words[1] &&
      mmap(0, 1, PROT_READ, MAP_PRIVATE, open(words[1], O_RDONLY), 0) == MAP_FAILED) return 1;
  puts("held");
  fflush(stdout);
  sleep(600);
}
PROGRAM
chmod +x "$sandbox"/stubs/*
export PATH="$sandbox/stubs:/usr/bin:/bin:/usr/sbin:/sbin"

die() { echo "Installer check failed: $*" >&2; exit 1; }
run() { bash "$installer" "$@"; }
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
app="$HOME/Applications/Yonda.app"
installs="$HOME/.local/share/yonda/installs"

# Every file with its contents and every link with its target, in the home directory.
state() { contents "$HOME"; }
contents() {
  (
    cd "$1"
    find . -type f ! -path "./${installs#"$HOME/"}/.lock" -print0 | sort -z | xargs -0 shasum
    find . -type l -print0 | sort -z | xargs -0 stat -f '%N -> %Y'
  )
}
same() { [[ "$(contents "$1")" == "$(contents "$2")" ]] || die "$2 is not what it was"; }
unchanged() {
  local before
  before=$(state)
  refuse "$@"
  [[ "$(state)" == "$before" ]] || die "$* changed something"
}
keep() { cp -cR "$HOME" "$sandbox/kept/$1"; }
restore() { rm -rf "$HOME"; cp -cR "$sandbox/kept/$1" "$HOME"; }
# another_build <app> <record>: what an earlier version would have put there.
another_build() {
  echo earlier > "$1/Contents/Resources/earlier"
  codesign --force --sign - "$1" 2>/dev/null
  codesign --verify --deep --strict "$1"
  codesign -dvvv "$1" 2>&1 | sed -n 's/^CDHash=//p' > "$2"
}
# hold <file> [<program>]: have an app open without starting Yonda. To the system a file
# that is mapped looks the same as one that runs.
hold() {
  rm -f "$sandbox/held"
  "${2:-$sandbox/hold}" "$1" > "$sandbox/held" &
  holder=$!
  until [[ -s "$sandbox/held" ]]; do sleep 0.05; done
}
let_go() { kill "$holder"; wait "$holder" 2>/dev/null || true; holder=''; }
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
    app|viewer)
      name=Yonda
      if [[ "$kind" == viewer ]]; then name=YondaViewer; fi
      bundle="$HOME/Applications/$name.app"
      # Not a link: macOS refuses notifications to an app that is only linked from there.
      test -d "$bundle" -a ! -L "$bundle"
      test -x "$bundle/Contents/MacOS/$name"
      codesign --verify --deep --strict "$bundle"
      test "$(readlink "$installs/$kind/$name.app")" = "$bundle" ;;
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
[[ "$output" == *"Could not delete $installs/.work, "*'cli itself is complete.'* && "$output" != *'Removed cli'* ]] ||
  die "about files left behind it said: $output"
[[ ! -e "$installs/cli" && ! -L "$bin/yonda" ]] || die 'the command is still there'
refuse "Could not delete $installs/.work, " --cli
chflags nouchg "$installs/.work/old/yonda"
run --cli
expect 'Removed cli' run --cli --uninstall
[[ ! -e "$installs/.work" ]] || die "left $installs/.work"

echo '== Interrupted at any step'
rm -rf "$HOME"
mkdir "$HOME"
keep nothing
for kind in app host viewer; do
  restore nothing
  run "--$kind" >/dev/null
  echo earlier > "$installs/$kind/earlier"
  case "$kind" in
    app) another_build "$app" "$installs/app/.yonda-bundle" ;;
    viewer) another_build "$HOME/Applications/YondaViewer.app" "$installs/viewer/.yonda-bundle" ;;
  esac
  keep "earlier $kind"
  interrupt "earlier $kind" "--$kind"
  # The viewer goes the way of the app, without the command.
  if [[ "$kind" == viewer ]]; then continue; fi
  interrupt nothing "--$kind"
  interrupt "earlier $kind" "--$kind" --uninstall
done
# What the installer of 0.1.0 made: the app in its own directory, and a link to it.
restore nothing
run --app >/dev/null
rm -r "$app"
rm "$installs/app/Yonda.app" "$installs/app/.yonda-bundle"
ditto -x -k "$packages"/Yonda-[0-9]*.zip "$installs/app"
ln -s "$installs/app/Yonda.app" "$app"
keep 'old layout'
interrupt 'old layout' --app
interrupt 'old layout' --app --uninstall
# Asked to stop, it puts things right itself, or finishes when that is a matter of renames.
restore 'earlier app'
before=$(state)
run --app >/dev/null
after=$(state)
for ((step = 1; ; step++)); do
  restore 'earlier app'
  echo 0 > "$sandbox/step"
  (signal=TERM kill_at=$step run --app) >/dev/null 2>&1 || true
  if [[ "$(cat "$sandbox/step")" -lt "$step" ]]; then break; fi
  now=$(state)
  [[ ! -e "$installs/.work" && ( "$now" == "$before" || "$now" == "$after" ) ]] ||
    die "stopped at step $step, it left: $now"
done
[[ "$step" -gt 5 ]] || die 'the installer was not stopped as intended'

echo '== An app that is replaced'
again='To macOS this build is a new app.'
restore 'earlier app'
expect "$again" run --app
if [[ "$(run --app)" == *"$again"* ]]; then die 'spoke of permissions for the same build'; fi
restore 'old layout'
rm -r "$app"
run --app
rm -r "$app"
run --app --uninstall
mkdir "$HOME/Applications/away"
chmod 555 "$HOME/Applications"
before=$(state)
reject --app
[[ "$(state)" == "$before" ]] || die 'left something after ~/Applications refused the app'
chmod 755 "$HOME/Applications"
restore nothing
# Any directory of another file system does.
ln -s /dev "$HOME/Applications"
refuse 'on another disk' --app
# The stat of GNU, which may come first on the PATH, takes -f for something else.
restore nothing
cat > "$sandbox/stubs/stat" <<'STUB'
#!/bin/bash
echo "stat: cannot read file system information for '%d': No such file or directory" >&2
echo "  File: \"${!#}\""
exit 1
STUB
chmod +x "$sandbox/stubs/stat"
run --app
rm "$sandbox/stubs/stat"

echo '== An app that is open'
for from in 'earlier app' 'old layout'; do
  restore "$from"
  hold "$app/Contents/MacOS/Yonda"
  unchanged 'Quit Yonda, then run this again.' --app
  unchanged 'Quit Yonda, then run this again.' --app --uninstall
  let_go
  # As a program that runs, and not only one that is looked at.
  cp "$sandbox/hold" "$app/Contents/MacOS/Yonda"
  hold '' "$app/Contents/MacOS/Yonda"
  unchanged 'Quit Yonda, then run this again.' --app
  let_go
done
restore 'earlier app'
(until [[ -e "$sandbox/downloading" ]]; do sleep 0.05; done; exec "$sandbox/hold" "$app/Contents/MacOS/Yonda" > "$sandbox/held") &
holder=$!
meanwhile='touch "$sandbox/downloading"; until [[ -s "$sandbox/held" ]]; do sleep 0.05; done' unchanged 'Quit Yonda, then run this again.' --app
let_go

echo '== An app from somewhere else'
# Another build, signed as well as ours, and one with our signature and a file added.
restore 'earlier app'
mkdir "$sandbox/foreign"
cp -cR "$app" "$sandbox/foreign/other.app"
restore nothing
run --app >/dev/null
cp -cR "$app" "$sandbox/foreign/marked.app"
echo mine > "$sandbox/foreign/marked.app/Contents/marker"
keep 'current app'
for foreign in "$sandbox"/foreign/*.app; do
  restore nothing
  mkdir "$HOME/Applications"
  cp -cR "$foreign" "$app"
  unchanged 'This installer did not put' --app
  restore 'current app'
  rm -r "$app"
  cp -cR "$foreign" "$app"
  unchanged 'This installer did not put' --app
  expect 'which this installer did not put there' run --app --uninstall
  same "$foreign" "$app"
  [[ ! -e "$installs/app" && ! -L "$bin/yonda" ]] || die 'uninstall left the command'
done
restore nothing
export foreign="$sandbox/foreign/other.app" app
meanwhile='cp -cR "$foreign" "$app"' refuse 'This installer did not put' --app
same "$foreign" "$app"
[[ ! -e "$installs/app" && ! -L "$bin/yonda" ]] || die 'a refused install left the command'
restore 'old layout'
rm "$app"
mv "$installs/app/Yonda.app" "$app"
unchanged "moved out of the installer's folder" --app
expect 'which this installer did not put there' run --app --uninstall
same "$sandbox/kept/old layout/${installs#"$HOME/"}/app/Yonda.app" "$app"

echo '== An app in /Applications'
restore 'earlier app'
mv "$app" "$elsewhere/"
same "$sandbox/foreign/other.app" "$elsewhere/Yonda.app"
unchanged 'was moved to' --app
expect 'to which it was moved' run --app --uninstall
same "$sandbox/foreign/other.app" "$elsewhere/Yonda.app"
[[ -z "$(find "$HOME" -type l)" ]] || die 'uninstall left links'
restore 'current app'
unchanged 'There is another Yonda.app in' --app
run --app --uninstall
same "$sandbox/foreign/other.app" "$elsewhere/Yonda.app"
rm -r "$elsewhere/Yonda.app"
# ~/Applications may be a link to it.
ln -s "$elsewhere" "$sandbox/link"
restore nothing
mv "$sandbox/link" "$HOME/Applications"
run --app
run --app
run --app --uninstall
[[ ! -e "$elsewhere/Yonda.app" ]] || die 'the app is still there'

echo '== An app that changes between an interruption and the next run'
work="$installs/.work"
# The new app is not there yet, has just been put there, and has its record moved as well.
after_1() { [[ -d "$work/was" && ! -e "$app" ]]; }
after_2() { [[ -d "$work/was" && -d "$app" && -d "$installs/app" ]]; }
after_3() { [[ -d "$work/was" && -d "$app" && ! -e "$installs/app" ]]; }
stop_after() {
  local step
  for ((step = 1; step < 20; step++)); do
    restore 'earlier app'
    echo 0 > "$sandbox/step"
    (kill_at=$step run --app) >/dev/null 2>&1 || true
    if "after_$1"; then return; fi
  done
  die "the installer never got to step $1"
}
restore 'earlier app'
earlier=$(state)
put_right() {
  expect 'No managed cli installation' recover && die 'uninstalled a missing component'
  [[ "$(state)" == "$earlier" && ! -e "$work" ]] || die "not as before: $1"
}
for step in 1 2 3; do
  for foreign in "$sandbox"/foreign/*.app; do
    stop_after "$step"
    rm -rf "$app"
    cp -cR "$foreign" "$app"
    unchanged "The one from before is at $work/was" --cli --uninstall
    same "$sandbox/foreign/other.app" "$work/was"
    rm -r "$app"
    put_right "another app after step $step"
  done
  stop_after "$step"
  rm -rf "$app"
  put_right "no app after step $step"
  stop_after "$step"
  rm -rf "$HOME/Applications"
  put_right "no ~/Applications after step $step"
  if [[ "$step" != 1 ]]; then
    stop_after "$step"
    hold "$app/Contents/MacOS/Yonda"
    unchanged 'An earlier change to Yonda was interrupted. Quit Yonda' --cli --uninstall
    let_go
    put_right "an open app after step $step"
  fi
done

echo '== From source'
restore nothing
run --app --from-source
test "$("$bin/yonda" version)" = "$expected_version"
run --app --uninstall
endless=yes bash "$installer" --cli --from-source >/dev/null 2>&1 &
killed=$!
until [[ -e "$sandbox/building" ]]; do sleep 0.1; done
kill -KILL "$killed"
wait "$killed" 2>/dev/null || true
rm "$sandbox/building"
# The build is still writing.
run --cli
until [[ -e "$sandbox/building" ]]; do sleep 0.1; done
touch "$sandbox/stop"
sleep 0.5
run --cli --uninstall
test -z "$(find "$installs" -name '.build.*')"
echo 'Installer checks passed.'
