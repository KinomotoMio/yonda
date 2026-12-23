#!/bin/bash
# Turn a clean source revision and its four signed ZIPs into release assets, and the site
# that serves the installer. With the directory of a landing page as its argument, that page
# is the home page. Without one, the home page leads to GitHub.
set -euo pipefail
page=${1:+$(cd "$1" && pwd)}
cd "$(dirname "$0")/.."
[ -z "$page" ] || [ -f "$page/index.html" ] || { echo "No index.html in $page" >&2; exit 1; }
version=$(awk -F '"' '/^version = / {print $2; exit}' Cargo.toml)
repo=$(git remote get-url origin)
repo=${repo%.git}
repo=${repo/git@github.com:/https://github.com/}
[[ "$repo" =~ ^https://github\.com/[a-zA-Z0-9_-]+/yonda$ ]] || { echo 'Expected a GitHub origin for yonda.' >&2; exit 1; }
git diff --exit-code HEAD --quiet || { echo 'Commit changes before packaging.' >&2; exit 1; }
out="build/release/$version-macos-arm64"
site=build/installer-site
# Nothing of an earlier page may stay behind and be served.
rm -rf "$site"
mkdir -p "$site"
[ -z "$page" ] || cp -R "$page/." "$site/"
git archive --format=zip -o "$out/yonda-source-$version.zip" HEAD
(
  cd "$out"
  shasum -a 256 ./Yonda{,Host,Viewer}-"$version"-macos-arm64.zip \
    "./yonda-cli-$version-macos-arm64.zip" "./yonda-source-$version.zip" > SHA256SUMS
  shasum -a 256 -c SHA256SUMS
)
{
  head -1 Scripts/install.sh
  echo "version='$version'"
  echo "release='$repo/releases/download/v$version'"
  printf "checksums='%s'\n" "$(cat "$out/SHA256SUMS")"
  sed '1,/# RELEASE/d' Scripts/install.sh
} > "$out/install.sh"
bash -n "$out/install.sh"
cp "$out/install.sh" "$site/install"
{
  [ -n "$page" ] || echo "/ $repo 302"
  echo "/releases $repo/releases 302"
} > "$site/_redirects"
cat > "$site/_headers" <<'HEADERS'
/install
  Content-Type: text/plain; charset=utf-8
  Cache-Control: no-cache
  X-Content-Type-Options: nosniff
HEADERS
