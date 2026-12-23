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

# What belongs to one component. An app is in ~/Applications itself, because macOS
# refuses notifications to one that is only linked from there. Its directory under
# $root has a link back, so that the yonda command keeps its path.
layout() {
  kind=$1 dest="$root/$1" app='' link='' target='' helper=''
  case "$kind" in
    app)    product=Yonda; item=Yonda.app; helper=Yonda.app/Contents/Helpers/yonda ;;
    viewer) product=YondaViewer; item=YondaViewer.app ;;
    host)   product=YondaHost; item=YondaHost; helper=YondaHost/yonda
            link="$HOME/.local/bin/YondaHost"; target="$dest/YondaHost/YondaHost" ;;
    cli)    product=yonda-cli; item=yonda; helper=yonda ;;
  esac
  if [[ "$item" == *.app ]]; then app="$HOME/Applications/$item"; fi
}

present() { [[ -e "$1" || -L "$1" ]]; }

# The signature's own hash. It changes with every build and is kept outside the bundle.
identity() { codesign -dvvv "$1" 2>&1 | sed -n 's/^CDHash=//p' || true; }

# Whether $1 is the very build recorded in $2, with nothing added or changed.
is_build() {
  [[ -d "$1" && ! -L "$1" && -s "$2" && "$(identity "$1")" == "$(cat "$2")" ]] &&
    codesign --verify --deep --strict "$1" 2>/dev/null
}

# The link of an earlier installer, or the very build that this one put there.
owns_app() {
  if [[ -L "$app" ]]; then [[ "$(readlink "$app")" == "$dest/$item" ]]; return; fi
  is_build "$app" "$dest/.yonda-bundle"
}

is_open() { [[ -n "$(/usr/sbin/lsof -a -d txt -t "$1/Contents/MacOS/$product" 2>/dev/null || true)" ]]; }

# mv puts a file inside a directory that is already there. Never do that to an app.
place() {
  if present "$2"; then echo "Yonda: There is something at $2 already." >&2; return 1; fi
  mv "$1" "$2"
}

# Whether the app may be replaced or removed now. Leaves the answer in $mine.
check_app() {
  mine=no
  [[ -n "$app" ]] || return 0
  if is_open "$dest/$item"; then fail "Quit $product, then run this again. Nothing was changed."; fi
  other="$shared/$item"
  if [[ "$other" -ef "$app" ]]; then other=''; fi
  if [[ -n "$other" ]] && present "$other"; then
    if ! present "$app" && is_build "$other" "$dest/.yonda-bundle"; then
      [[ "$remove" == yes ]] || fail "$item was moved to $shared. Move it back to ~/Applications, where the installer keeps it, then run this again."
      echo "Left $other, to which it was moved."
    elif [[ "$remove" == no ]]; then
      fail "There is another $item in $shared. Move it to the Trash first, or keep that one and update it by hand. --cli installs the command alone."
    fi
  fi
  if present "$app"; then
    if owns_app; then mine=yes
    elif [[ "$remove" == yes ]]; then echo "Left $app, which this installer did not put there, or which was changed since."
    elif [[ -f "$dest/.yonda-install" && ! -e "$dest/.yonda-bundle" ]] && ! present "$dest/$item"; then
      fail "$item was moved out of the installer's folder to $app. Move it to the Trash, then run this again to have it managed."
    else fail "This installer did not put $app there, or it was changed since. Move it to the Trash, then run this again."
    fi
  fi
}

# A change is a row of renames, and the last one takes $tmp/new away. While that is
# still there, put everything back. This reads the disk only, so that the next run can do
# it for one that was killed. People may have touched ~/Applications in between: look at
# what is there before moving anything, and leave alone what this installer did not put there.
settle() {
  local undone='' placed=no
  for undone in app host viewer cli ''; do
    if [[ -e "$tmp/ready-$undone" ]]; then break; fi
  done
  if [[ -n "$undone" ]]; then
    layout "$undone"
    if [[ -d "$tmp/new" ]]; then
      if [[ -n "$app" ]] && present "$app"; then
        if ! present "$tmp/$item" && is_build "$app" "$tmp/new/.yonda-bundle"; then
          placed=yes
          if is_open "$app"; then
            echo "Yonda: An earlier change to $product was interrupted. Quit $product, then run this again." >&2
            return 1
          fi
        elif present "$tmp/was"; then
          echo "Yonda: An earlier change was interrupted, and there is another $item at $app now." >&2
          echo "The one from before is at $tmp/was. Move the other one to the Trash, then run this again." >&2
          return 1
        fi
      fi
      if [[ "$placed" == yes ]]; then place "$app" "$tmp/$item" || return 1; fi
      if present "$tmp/was"; then
        if ! mkdir -p "$HOME/Applications"; then
          echo "Yonda: An earlier change was interrupted, and ~/Applications cannot be made." >&2
          echo "The $item from before is at $tmp/was. Put ~/Applications right, then run this again." >&2
          return 1
        fi
        place "$tmp/was" "$app" || return 1
      fi
      if [[ -d "$tmp/old" ]]; then place "$tmp/old" "$dest" || return 1; fi
      echo "An interrupted change to $undone was undone."
    fi
    if ! present "$dest"; then
      if [[ -n "$link" && "$(readlink "$link")" == "$target" ]]; then unlink "$link" || return 1; fi
      if [[ -n "$helper" && "$(readlink "$bin")" == "$dest/$helper" ]]; then unlink "$bin" || return 1; fi
    fi
    rm "$tmp/ready-$undone" || return 1
  fi
  # Nothing in there is needed any more.
  if ! rm -rf "$tmp"; then
    echo "Yonda: Could not delete $tmp, which is not needed any more. Delete it before running this again." >&2
    if [[ "$finished" == yes ]]; then echo "The change to $kind itself is complete." >&2; fi
    return 1
  fi
}

cleanup() {
  trap '' HUP INT TERM
  if [[ -n "$build" ]]; then rm -rf "$build" 2>/dev/null || true; fi
  settle || exit 1
  if [[ "$removed" == yes ]]; then echo "Removed $kind. User settings were kept."; fi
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
  bin="$HOME/.local/bin/yonda"
  shared=/Applications
  mkdir -p "$root"
  [[ ! -e "$root/.stage" ]] || fail "An earlier installer stopped halfway. Inspect $root/.stage before retrying."
  # The system lets go of this lock when the script and what it started have ended, however they do.
  exec 9>"$root/.lock"
  locked=0
  lockf -s -t 0 9 || locked=$?
  case "$locked" in
    0) ;;
    75) fail 'Another install is running.' ;;
    *) fail "Could not lock $root/.lock (lockf ended with $locked)." ;;
  esac
  tmp="$root/.work" build='' removed=no finished=no
  chosen=$kind
  settle || exit 1
  # A build outlives an installer that was killed, and may still write here.
  rm -rf "$root"/.build.* 2>/dev/null || true
  trap cleanup EXIT
  layout "$chosen"
  mkdir -m 700 "$tmp"

  if present "$dest"; then
    [[ ! -L "$dest" && -f "$dest/.yonda-install" && "$(cat "$dest/.yonda-install")" == "$kind" ]] ||
      fail "Unmanaged directory at $dest"
  elif [[ "$remove" == yes ]]; then
    fail "No managed $kind installation."
  fi
  if [[ -n "$link" ]]; then check_link "$link" "$target"; fi
  if [[ -n "$helper" ]]; then check_link "$bin" "$dest/$helper"; fi
  check_app
  if [[ "$remove" == yes ]]; then
    trap '' HUP INT TERM
    mkdir "$tmp/new"
    : > "$tmp/ready-$kind"
    if [[ "$mine" == yes ]]; then place "$app" "$tmp/was"; fi
    place "$dest" "$tmp/old"
    rmdir "$tmp/new"
    # The links and the files go in cleanup, which then says so.
    removed=yes finished=yes
    return
  fi
  if [[ -n "$app" ]]; then
    mkdir -p "$HOME/Applications"
    # By its path, because the stat of GNU coreutils takes other options.
    [[ "$(/usr/bin/stat -L -f %d "$HOME/Applications")" == "$(/usr/bin/stat -f %d "$tmp")" ]] ||
      fail '~/Applications is on another disk, where an app cannot be replaced in one step.'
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
    build=$(mktemp -d "$root/.build.XXXXXX")
    ditto -x -k "$tmp/$archive" "$build"
    (cd "$build" && make "$kind") 9>&-
    mv "$build/build/$item" "$payload/"
    cp "$build/LICENSE-MIT" "$build/LICENSE-APACHE" "$payload/"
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
  before=''
  if [[ -n "$app" ]]; then
    identity "$payload/$item" > "$payload/.yonda-bundle"
    [[ -s "$payload/.yonda-bundle" ]] || fail "Cannot read the signature of $item"
    mv "$payload/$item" "$tmp/$item"
    ln -s "$app" "$payload/$item"
    # A download or a build takes long enough to open it again, or to put another there.
    check_app
    if [[ "$mine" == yes ]]; then before=$(identity "$app/"); fi
  fi
  # From here on it takes no time, and is not to be interrupted.
  trap '' HUP INT TERM
  : > "$tmp/ready-$kind"
  if [[ -n "$link$helper" ]]; then mkdir -p "$(dirname "$bin")"; fi
  if [[ -n "$link" && ! -L "$link" ]]; then ln -s "$target" "$link"; fi
  if [[ -n "$helper" && ! -L "$bin" ]]; then ln -s "$dest/$helper" "$bin"; fi
  if [[ -n "$app" ]]; then
    if [[ "$mine" == yes ]]; then place "$app" "$tmp/was"; fi
    place "$tmp/$item" "$app"
  fi
  if [[ -d "$dest" ]]; then place "$dest" "$tmp/old"; fi
  place "$payload" "$dest"
  finished=yes
  case "$kind" in
    app|viewer) echo "Open $app" ;;
    host) echo "Start sharing with $link" ;;
    cli) echo "Try $bin version" ;;
  esac
  if [[ "$kind" == app && -n "$before" && "$before" != "$(cat "$dest/.yonda-bundle")" ]]; then
    echo 'To macOS this build is a new app. To share windows from this Mac, allow it again in'
    echo 'System Settings > Privacy & Security, under Screen & System Audio Recording and Accessibility.'
    echo 'If Yonda is already on in a list, remove it there with the minus button first.'
  fi
  if [[ -n "$helper" && "$(command -v yonda || true)" != "$bin" ]]; then
    echo 'Check which yonda your shell and SSH run. An earlier CLI can take precedence.'
    echo 'For this shell, run: export PATH="$HOME/.local/bin:$PATH"'
  fi
}

# With curl | bash the entire script must arrive before installation begins.
main "$@"
