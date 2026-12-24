#!/bin/bash
# Build one product for this Mac, or stage all four for local distribution.
# With no arguments build the full app, as Scripts/check.sh expects.
# --bindings-only prepares the generated files for SwiftPM and CI.
set -euo pipefail
cd "$(dirname "$0")/.."

mode=${1-app}
distribution=local
# Source builds must work without a developer account or keychain access.
# Use a named signing identity only when the builder selects one explicitly.
identity="${YONDA_SIGN_IDENTITY:--}"
bundle_id=io.github.kinomotomio.yonda
case "$mode" in
  app|host|viewer|cli|release|--bindings-only) ;;
  notarize)
    # Resolve a valid Developer ID before building. Never fall back to ad hoc signing.
    identity="$(./Scripts/notarize-apple.sh identity)"
    : "${YONDA_NOTARY_PROFILE:?Set YONDA_NOTARY_PROFILE to a notarytool keychain profile}"
    distribution=notarized
    mode=release
    ;;
  *) echo "usage: $0 [app|host|viewer|cli|release|notarize|--bindings-only]" >&2; exit 2 ;;
esac

# Keep the standalone command independent of Xcode and Swift.
if [ "$mode" = cli ]; then
  cargo build --release --locked --quiet -p yonda-cli
  mkdir -p build
  install -m 755 target/release/yonda build/yonda
  echo "command: build/yonda"
  exit 0
fi

# Native code in the Rust dependencies must run on the same macOS as the Swift targets.
export MACOSX_DEPLOYMENT_TARGET=26.0
if [ "$mode" = release ]; then
  # Rust panic locations include absolute paths to dependency sources.
  export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$HOME=/build"
fi
LIB=target/release/libyonda_core.a
PACKAGE=platforms/darwin
GENERATED="$PACKAGE/Generated"
BINDINGS="$PACKAGE/Sources/Shared/YondaCore"
FRAMEWORK="$PACKAGE/YondaCoreFFI.xcframework"

cargo build --release --locked --quiet -p yonda-ffi -p yonda-bindgen -p yonda-cli

rm -rf "$GENERATED" "$FRAMEWORK" "$BINDINGS"
mkdir -p "$GENERATED/Headers" "$BINDINGS"
target/release/uniffi-bindgen-swift --swift-sources "$LIB" "$BINDINGS"
# The module must carry the name the generated Swift imports, in a file SwiftPM looks for.
target/release/uniffi-bindgen-swift --headers --modulemap --module-name yonda_coreFFI \
  --modulemap-filename module.modulemap "$LIB" "$GENERATED/Headers"
xcodebuild -create-xcframework -library "$LIB" -headers "$GENERATED/Headers" \
  -output "$FRAMEWORK" >/dev/null
echo "bindings: $BINDINGS, $FRAMEWORK"
[ "${1:-}" = "--bindings-only" ] && exit 0

case "$mode" in
  app)     set -- --product Yonda ;;
  viewer)  set -- --product YondaViewer ;;
  host)    set -- --product YondaHost ;;
  release) set -- ;;
esac
swift build -c release --package-path "$PACKAGE" "$@"
PRODUCTS="$(swift build -c release --package-path "$PACKAGE" --show-bin-path)"
VERSION="$(target/release/yonda version)"

# Stage before replacing anything. Packaging never touches the running development app.
mkdir -p build
stage="$(mktemp -d build/.yonda.XXXXXX)"
trap 'rm -rf "$stage"' EXIT

sign() {
  local path="$1"
  shift
  if [ "$distribution" = notarized ]; then
    codesign --force --sign "$identity" --options runtime --timestamp "$@" "$path"
  else
    codesign --force --sign "$identity" "$path"
  fi
  codesign --verify --strict "$path"
}

copy_swift() {
  cp "$PRODUCTS/$1" "$2/$1"
  if [ "$mode" = release ]; then
    # Remove Swift's local object-file paths from the staged executable only.
    strip -S "$2/$1"
  fi
}

# The microphone for other programs, which `yonda microphone install` takes from the app.
# Only the audio service loads it, so nothing here links to it.
driver() {
  local source="$PACKAGE/Drivers/YondaMicrophone" out="$1/YondaMicrophone.driver" arch archs=()
  for arch in $(lipo -archs "$PRODUCTS/Yonda"); do archs+=(-arch "$arch"); done
  mkdir -p "$out/Contents/MacOS"
  cp "$source/Info.plist" "$out/Contents/"
  xcrun clang "${archs[@]}" -std=c17 -O2 -Wall -Wextra -Werror -Wno-unused-parameter -fvisibility=hidden \
    -bundle -framework CoreFoundation -o "$out/Contents/MacOS/YondaMicrophone" "$source/YondaMicrophone.c"
  sign "$out"
}

bundle() {
  local name="$1" suffix="$2" app="$stage/$1.app"
  mkdir -p "$app/Contents/MacOS"
  copy_swift "$name" "$app/Contents/MacOS"
  if [ "$name" = Yonda ]; then
    mkdir -p "$app/Contents/Helpers"
    cp "$stage/yonda" "$app/Contents/Helpers/yonda"
  fi
  cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleLocalizations</key><array><string>en</string><string>zh-Hans</string></array>
  <key>CFBundleExecutable</key><string>$name</string>
  <key>CFBundleIdentifier</key><string>$bundle_id$suffix</string>
  <key>CFBundleName</key><string>$name</string>
  <key>CFBundleDisplayName</key><string>$name</string>
  <key>CFBundleIconFile</key><string>Yonda</string>
  <key>CFBundleIconName</key><string>Yonda</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>$VERSION</string>
  <key>CFBundleVersion</key><string>$VERSION</string>
  <key>LSMinimumSystemVersion</key><string>26.0</string>
  <key>LSApplicationCategoryType</key><string>public.app-category.developer-tools</string>
  <key>NSHighResolutionCapable</key><true/>
  <key>NSMicrophoneUsageDescription</key><string>A page you opened in Yonda wants to use the microphone.</string>
</dict>
</plist>
PLIST
  # Drawn in Icon Composer's format, from which the system makes every size and appearance.
  mkdir -p "$app/Contents/Resources"
  # A process that stays between builds does the work, in the directory it was first called
  # from. While another checkout builds that is the other one, so the paths are whole.
  xcrun actool "$PWD/$PACKAGE/Icon/Yonda.icon" --compile "$PWD/$app/Contents/Resources" --app-icon Yonda \
    --platform macosx --minimum-deployment-target "$MACOSX_DEPLOYMENT_TARGET" \
    --output-partial-info-plist "$PWD/$stage/icon.plist" --errors --output-format human-readable-text >/dev/null
  cp -R "$PACKAGE"/Localization/*.lproj "$app/Contents/Resources/"
  if [ "$name" = Yonda ]; then driver "$app/Contents/Resources"; fi
  # Without its reason macOS ends an app that asks for the microphone, so a build that lost
  # it fails here.
  plutil -extract NSMicrophoneUsageDescription raw "$app/Contents/Info.plist" >/dev/null
  plutil -extract NSMicrophoneUsageDescription raw "$app/Contents/Resources/zh-Hans.lproj/InfoPlist.strings" >/dev/null
  # The hardened runtime, which only a notarized build has, wants to be told of it as well.
  sign "$app" --entitlements "$PACKAGE/App.entitlements"
}

case "$mode" in
  app|host|release)
    cp target/release/yonda "$stage/yonda"
    sign "$stage/yonda" --identifier "$bundle_id.cli"
    ;;
esac
case "$mode" in app|release) bundle Yonda "" ;; esac
case "$mode" in viewer|release) bundle YondaViewer .viewer ;; esac
case "$mode" in
  host|release)
    mkdir "$stage/YondaHost"
    cp "$stage/yonda" "$stage/YondaHost/"
    copy_swift YondaHost "$stage/YondaHost"
    sign "$stage/YondaHost/YondaHost" --identifier "$bundle_id.host"
    ;;
esac

case "$mode" in
  release) ./Scripts/package-apple.sh "$stage" "$VERSION" "$distribution"; exit 0 ;;
  app) output=Yonda.app ;;
  viewer) output=YondaViewer.app ;;
  host) output=YondaHost ;;
esac
rm -rf "build/$output"
mv "$stage/$output" "build/$output"
echo "built: build/$output"
