#!/bin/bash
# Called only by make notarize. The profile names an item in the user's keychain.
set -euo pipefail

if [ "${1:-}" = identity ]; then
  # Accept a full name or fingerprint. A partial name could select another team.
  security find-identity -v -p codesigning | awk -F '"' '
    BEGIN { wanted = ENVIRON["YONDA_SIGN_IDENTITY"] }
    $2 ~ /^Developer ID Application: / {
      split($1, words, " ")
      hash = words[2]
      if (wanted == "" || wanted == $2 || toupper(wanted) == toupper(hash))
        hashes[hash] = 1
    }
    END {
      if (length(hashes) != 1) {
        print "Need one valid Developer ID Application identity. Install it or set YONDA_SIGN_IDENTITY to its fingerprint." > "/dev/stderr"
        exit 1
      }
      for (hash in hashes) print hash
    }'
  exit 0
fi

[ "${1:-}" = submit ] || exit 2
products="${2:?missing extracted products}"
work="${3:?missing working directory}"
profile="${YONDA_NOTARY_PROFILE:?missing notarytool keychain profile}"

# One submission covers every signed executable. Keep the ZIP and response
# outside the directory of products so they cannot end up in a download.
ditto -c -k --norsrc "$products" "$work/submission.zip"
echo "Submitting all four products to Apple for notarization."
result="$work/submission.json"
status=0
xcrun notarytool submit "$work/submission.zip" --keychain-profile "$profile" \
  --wait --output-format json > "$result" || status=$?
id="$(plutil -extract id raw "$result" 2>/dev/null || true)"
state="$(plutil -extract status raw "$result" 2>/dev/null || true)"
if [ -n "$id" ]; then echo "Apple submission $id ($state)"; fi
if [ "$status" -ne 0 ] || [ -z "$id" ] || [ "$state" != Accepted ]; then
  echo "Apple did not confirm acceptance. No distribution archives created." >&2
  if [ -n "$id" ]; then
    echo "Inspect with: xcrun notarytool log $id --keychain-profile \"\$YONDA_NOTARY_PROFILE\"" >&2
  fi
  exit 1
fi

# ZIP files and standalone executables cannot carry stapled tickets.
for app in Yonda.app YondaViewer.app; do
  xcrun stapler staple "$products/$app"
done
for binary in YondaHost/YondaHost yonda; do
  codesign --verify --strict --check-notarization "$products/$binary"
done
