#!/bin/bash
# Load the microphone plug-in in a process of its own and try it there. Installs nothing.
#   Scripts/check-microphone.sh [path to YondaMicrophone.driver]
set -euo pipefail
cd "$(dirname "$0")/.."
driver="${1:-build/Yonda.app/Contents/Resources/YondaMicrophone.driver}"
out="$(mktemp -d)"
trap 'rm -rf "$out"' EXIT
codesign --verify --strict "$driver"
xcrun clang -std=c17 -O1 -Wall -Wextra -Werror -Wno-unused-parameter -Wno-four-char-constants \
  -framework CoreFoundation -o "$out/check" platforms/darwin/Drivers/check-microphone.c
"$out/check" "$driver"
