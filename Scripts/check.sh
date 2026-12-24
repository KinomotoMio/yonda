#!/bin/sh
# Everything a change has to pass before it is committed. Run from anywhere.
#
#   Scripts/check.sh          formatting, lints, every Rust test (the rules about what may
#                             live where among them), and the core built for platforms that
#                             have no adapter yet
#   Scripts/check.sh --all    also builds the Mac app, checks its microphone plug-in, the
#                             native dependencies and translations, runs Swift tests and
#                             exercises the app end to end (macOS)
set -eu
cd "$(dirname "$0")/.."

step() { printf '\n== %s\n' "$1"; }

step "formatting"
cargo fmt --check

step "lints"
cargo clippy --workspace --all-targets --quiet -- -D warnings

step "tests"
# Said in a line when they pass. When one fails, everything cargo printed is shown, which
# names the test and why.
if output=$(cargo test --workspace --quiet 2>&1); then
    printf '%s\n' "$output" | awk '/^test result/ { passed += $4 } END { printf "%d passed\n", passed }'
else
    printf '%s\n' "$output"
    exit 1
fi

# The core is the same on every platform. Building it for one that has no adapter, and for
# one that has no operating system at all, is what shows it.
CORE="-p yonda-protocol -p yonda-host -p yonda-client"
for target in x86_64-pc-windows-msvc wasm32-unknown-unknown; do
    if rustup target list --installed 2>/dev/null | grep -qx "$target"; then
        step "core for $target"
        # shellcheck disable=SC2086
        cargo check --quiet --target "$target" $CORE
    else
        step "core for $target: skipped (rustup target add $target)"
    fi
done

if [ "${1:-}" = "--all" ]; then
    step "the Mac app"
    ./Scripts/build-apple.sh
    step "the microphone plug-in, in a process of its own"
    ./Scripts/check-microphone.sh
    step "Swift module boundaries"
    ./Scripts/check-darwin.py
    step "Swift tests"
    (cd platforms/darwin && swift test --quiet)
    step "translations"
    ./Scripts/check-strings.py
    step "end to end"
    YONDA_TEST_SWIFT_PACKAGE=platforms/darwin ./Scripts/integration-test.sh
fi

printf '\nAll passed.\n'
