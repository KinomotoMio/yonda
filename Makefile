# The names people try first, for what the scripts in Scripts/ do. The work is there.
#
#   make check       everything a change has to pass before it is committed
#   make check-all   also builds the Mac app and runs it end to end (macOS; replaces
#                    build/Yonda.app, which ends a copy of Yonda running from there)
#   make app         builds build/Yonda.app
#   make viewer      builds build/YondaViewer.app
#   make host        builds build/YondaHost/ with its SSH helper
#   make cli         builds build/yonda (Rust only)
#   make release     packages all four for local testing under build/release/
#   make notarize    signs and submits to Apple, then packages under build/notarized/

# The Apple builds regenerate the same bindings and framework.
.NOTPARALLEL:
.PHONY: check check-all app host viewer cli release notarize

check:
	./Scripts/check.sh

check-all:
	./Scripts/check.sh --all

app host viewer cli release notarize:
	./Scripts/build-apple.sh $@
