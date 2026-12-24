#!/bin/bash
# Internal to build-apple.sh. Only archive named products from this build, then
# check the extracted copies before notarization or local use.
set -euo pipefail
stage="${1:?missing staging directory}"
version="${2:?missing version}"
distribution="${3:-local}"
arch="$(lipo -archs "$stage/yonda")"
tag="$version-macos-$arch"
out="$stage/archives"
check="$stage/extracted"
mkdir "$out" "$check"

archive() {
  local zip="$out/$1-$tag.zip"
  if [ -d "$stage/$2" ]; then
    ditto -c -k --norsrc --keepParent "$stage/$2" "$zip"
  else
    # ditto --keepParent includes the staging directory for a single file.
    zip -q -X -j "$zip" "$stage/$2"
  fi
  ditto -x -k "$zip" "$check"
}
archive Yonda Yonda.app
archive YondaViewer YondaViewer.app
archive YondaHost YondaHost
archive yonda-cli yonda

for name in Yonda YondaViewer; do
  app="$check/$name.app"
  codesign --verify --deep --strict "$app"
  plist="$app/Contents/Info.plist"
  test "$(plutil -extract CFBundleExecutable raw "$plist")" = "$name"
  test "$(plutil -extract CFBundleShortVersionString raw "$plist")" = "$version"
done
for bin in Yonda.app/Contents/MacOS/Yonda YondaViewer.app/Contents/MacOS/YondaViewer \
           Yonda.app/Contents/Resources/YondaMicrophone.driver/Contents/MacOS/YondaMicrophone \
           YondaHost/YondaHost yonda; do
  test -x "$check/$bin"
  if LC_ALL=C grep -aFq -- "$HOME/" "$check/$bin"; then
    echo "Local home directory found in $bin" >&2
    exit 1
  fi
  lipo -verify_arch "$arch" "$check/$bin"
  codesign --verify --strict "$check/$bin"
done
for helper in Yonda.app/Contents/Helpers/yonda YondaHost/yonda; do
  test -x "$check/$helper"
  cmp "$check/yonda" "$check/$helper"
done
test "$("$check/yonda" version)" = "$version"

if [ "$distribution" = notarized ]; then
  ./Scripts/notarize-apple.sh submit "$check" "$stage"
  # Rebuild the two app ZIPs after stapling. Validate a fresh extraction so a
  # ticket left over from the original bundle cannot mask a packaging error.
  for name in Yonda YondaViewer; do
    zip="$name-$tag.zip"
    ditto -c -k --keepParent "$check/$name.app" "$stage/$zip"
    ditto -x -k "$stage/$zip" "$stage/final"
    app="$stage/final/$name.app"
    codesign --verify --deep --strict "$app"
    xcrun stapler validate "$app"
    syspolicy_check distribution "$app"
    mv "$stage/$zip" "$out/$zip"
  done
  destination="build/notarized/$tag"
  label="Notarized archives"
else
  destination="build/release/$tag"
  label="Local test archives (not notarized)"
fi
if command -v uv >/dev/null; then
  uv run --offline python Scripts/package-licenses.py "$out" "$tag"
else
  /usr/bin/python3 Scripts/package-licenses.py "$out" "$tag"
fi
(cd "$out" && shasum -a 256 ./*.zip > SHA256SUMS && shasum -a 256 -c SHA256SUMS)
mkdir -p "$(dirname "$destination")"
rm -rf "$destination"
mv "$out" "$destination"
echo "$label: $destination"
