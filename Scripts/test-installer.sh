#!/bin/bash
# Run against the finished release ZIPs, without contacting GitHub or installing
# anything in the developer's home directory.
set -euo pipefail
cd "$(dirname "$0")/.."
export packages="$PWD/${1:?pass the release directory relative to the repository}"
test -f "$packages/install.sh"
sandbox=$(mktemp -d)
trap 'rm -rf "$sandbox"' EXIT
export HOME="$sandbox/home with spaces"
mkdir "$HOME"
cat > "$sandbox/curl" <<'STUB'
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
chmod +x "$sandbox/curl"
export PATH="$sandbox:/usr/bin:/bin:/usr/sbin:/sbin"
run() { bash "$packages/install.sh" "$@"; }
reject() {
  if run "$@"; then echo "Unexpected success: $*" >&2; exit 1; fi
}
bin="$HOME/.local/bin"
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
    test "$("$bin/yonda" version)" = "$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)"
  fi
  run "--$kind" --uninstall
  test ! -e "$HOME/.local/share/yonda/installs/$kind"
  test -z "$(find "$HOME" -type l)"
done
echo manual > "$bin/yonda"
reject --app
test "$(cat "$bin/yonda")" = manual
reject --host --cli
reject --cli --uninstall --from-source
echo 'Installer checks passed.'
