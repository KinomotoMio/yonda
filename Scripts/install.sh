#!/bin/bash
# prepare-installer.sh inserts the release URL and trusted archive hashes here.
# RELEASE
set -euo pipefail

fail() { printf 'Yonda: %s\n' "$*" >&2; exit 1; }
usage() {
  echo 'Usage: bash install.sh [--app | --host | --viewer | --cli] [--from-source | --uninstall]'
  echo 'Omit the component for a menu. Repeat an install to upgrade that component.'
}

choose() {
  cat <<'MENU'
  1. Full app     Share and view windows, with the CLI
  2. Host         Share from Terminal, with the CLI
  3. Viewer       Connect to another Mac
  4. CLI          Mirror ports and transfer files
MENU
  printf 'Select a component [1-4]: ' >&2
  read -r answer </dev/tty || fail 'No terminal. Specify a component flag.'
  case "$answer" in
    1) kind=app ;; 2) kind=host ;; 3) kind=viewer ;; 4) kind=cli ;;
    *) fail 'No component selected.' ;;
  esac
}

# Never replace a manually installed helper or one owned by another component.
check_link() {
  if [[ -L "$1" ]]; then
    [[ "$(readlink "$1")" == "$2" ]] || fail "Conflicting link at $1. Check its owner before switching components."
  elif [[ -e "$1" ]]; then
    fail "Existing installation at $1. Move it aside first."
  fi
}

cleanup() {
  if [[ "$committed" == no ]]; then
    if [[ "$made_bin" == yes ]]; then unlink "$bin"; fi
    if [[ "$made_link" == yes ]]; then unlink "$link"; fi
  fi
  if [[ -d "$tmp/old" && ! -e "$dest" ]]; then
    mv "$tmp/old" "$dest" || return 1
  fi
  rm -rf "$tmp"
}

main() {
  kind='' source_build=no remove=no
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --app|--viewer|--host|--cli)
        [[ -z "$kind" ]] || fail 'Choose one component.'
        kind=${1#--} ;;
      --from-source) source_build=yes ;;
      --uninstall) remove=yes ;;
      --help|-h) usage; return ;;
      *) usage >&2; fail "Unknown argument $1" ;;
    esac
    shift
  done
  [[ "$remove" == no || "$source_build" == no ]] || fail 'Choose either install or uninstall.'
  [[ -n "${release:-}" ]] || fail 'Use the install.sh asset from a published release.'
  [[ "$HOME" == /* && "$HOME" != / ]] || fail 'Expected an absolute home directory.'
  [[ "$(uname -s)" == Darwin && "$(uname -m)" == arm64 ]] || fail 'Use a native Apple silicon Mac terminal.'
  [[ "$(sw_vers -productVersion | cut -d. -f1)" -ge 26 ]] || fail 'Requires macOS 26 or later.'
  echo "Yonda $version"
  if [[ "$remove" == yes ]]; then echo 'Uninstall a managed component'; fi
  [[ -n "$kind" ]] || choose
  root="$HOME/.local/share/yonda/installs"
  dest="$root/$kind"
  bin="$HOME/.local/bin/yonda"
  case "$kind" in
    app)    product=Yonda; item=Yonda.app; helper=Yonda.app/Contents/Helpers/yonda ;;
    viewer) product=YondaViewer; item=YondaViewer.app; helper='' ;;
    host)   product=YondaHost; item=YondaHost; helper=YondaHost/yonda ;;
    cli)    product=yonda-cli; item=yonda; helper=yonda ;;
  esac
  link='' target=''
  case "$kind" in
    app|viewer) link="$HOME/Applications/$item"; target="$dest/$item" ;;
    host) link="$HOME/.local/bin/YondaHost"; target="$dest/YondaHost/YondaHost" ;;
  esac
  mkdir -p "$root"
  tmp="$root/.stage"
  mkdir -m 700 "$tmp" || fail "Another install may be running. Inspect $tmp before retrying."
  committed=no made_link=no made_bin=no
  trap cleanup EXIT
  if [[ -e "$dest" || -L "$dest" ]]; then
    [[ ! -L "$dest" && -f "$dest/.yonda-install" && "$(cat "$dest/.yonda-install")" == "$kind" ]] ||
      fail "Unmanaged directory at $dest"
  elif [[ "$remove" == yes ]]; then
    fail "No managed $kind installation."
  fi
  if [[ -n "$link" ]]; then check_link "$link" "$target"; fi
  if [[ -n "$helper" ]]; then check_link "$bin" "$dest/$helper"; fi
  if [[ "$remove" == yes ]]; then
    if [[ -L "$link" ]]; then unlink "$link"; fi
    if [[ -n "$helper" && -L "$bin" ]]; then unlink "$bin"; fi
    rm -rf "$dest"
    echo "Removed $kind. User settings were kept."
    return
  fi

  archive="$product-$version-macos-arm64.zip"
  if [[ "$source_build" == yes ]]; then
    command -v cargo >/dev/null || fail 'Install stable Rust first.'
    xcode-select -p >/dev/null || fail 'Install the Xcode command line tools first.'
    if [[ "$kind" != cli ]]; then
      xcodebuild -version >/dev/null || fail 'Select full Xcode with the macOS 26 SDK first.'
    fi
    archive="yonda-source-$version.zip"
  else
    echo 'Ad hoc signed, not notarized. macOS may block downloaded software.'
  fi
  echo "Downloading $archive"
  curl --proto '=https' --proto-redir '=https' -fsSL --retry 2 "$release/$archive" -o "$tmp/$archive"
  expected=$(printf '%s\n' "$checksums" | awk -v name="./$archive" '$2 == name {print $1}')
  [[ "$expected" =~ ^[a-f0-9]{64}$ ]] || fail 'Missing or ambiguous checksum.'
  (cd "$tmp" && printf '%s  %s\n' "$expected" "$archive" | shasum -a 256 -c -) || fail 'Checksum mismatch.'
  payload="$tmp/new"
  mkdir "$payload"
  if [[ "$source_build" == yes ]]; then
    ditto -x -k "$tmp/$archive" "$tmp/src"
    (cd "$tmp/src" && make "$kind")
    mv "$tmp/src/build/$item" "$payload/"
    cp "$tmp/src/LICENSE-MIT" "$tmp/src/LICENSE-APACHE" "$payload/"
  else
    ditto -x -k "$tmp/$archive" "$payload"
  fi
  case "$kind" in
    app|viewer) executable="$item/Contents/MacOS/$product" ;;
    host) executable=YondaHost/YondaHost ;;
    cli) executable=yonda ;;
  esac
  [[ -x "$payload/$executable" ]] || fail "Missing $executable"
  codesign --verify --strict "$payload/$executable"
  if [[ "$item" == *.app ]]; then codesign --verify --deep --strict "$payload/$item"; fi
  if [[ -n "$helper" ]]; then
    [[ -x "$payload/$helper" ]] || fail "Missing $helper"
    codesign --verify --strict "$payload/$helper"
  fi

  printf '%s\n' "$kind" > "$payload/.yonda-install"
  if [[ -n "$link" ]]; then mkdir -p "$(dirname "$link")"; fi
  if [[ -n "$helper" ]]; then mkdir -p "$(dirname "$bin")"; fi
  if [[ -n "$link" && ! -L "$link" ]]; then ln -s "$target" "$link"; made_link=yes; fi
  if [[ -n "$helper" && ! -L "$bin" ]]; then ln -s "$dest/$helper" "$bin"; made_bin=yes; fi
  if [[ -d "$dest" ]]; then mv "$dest" "$tmp/old"; fi
  mv "$payload" "$dest"
  committed=yes
  case "$kind" in
    app|viewer) echo "Open $link" ;;
    host) echo "Start sharing with $link" ;;
    cli) echo "Try $bin version" ;;
  esac
  if [[ -n "$helper" && "$(command -v yonda || true)" != "$bin" ]]; then
    echo 'Check which yonda your shell and SSH run. An earlier CLI can take precedence.'
    echo 'For this shell, run: export PATH="$HOME/.local/bin:$PATH"'
  fi
}

# With curl | bash the entire script must arrive before installation begins.
main "$@"
