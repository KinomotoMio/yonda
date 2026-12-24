# For agents working in this repository

Yonda lets one machine (the *host*) be used as a dev machine from another (the *client*):
its windows, its dev-server ports, files dropped on it. Rust core, Swift on Apple platforms.
Only macOS has been run so far; the code is arranged so that other platforms are additions.

## Where things are, and what each place may hold

```
crates/core/        the same on every platform; reaches nothing outside the process
  yonda-protocol     messages and formats
  yonda-host         a host's decisions: ports, share (window sessions), pacing, record
  yonda-client       a client's decisions: mirroring, the window channel, viewer state
crates/adapters/    one platform or one technology each, behind the core's interfaces
  yonda-unix         macOS and Linux: ssh, sockets, libproc, libc, the environment
  yonda-direct       QUIC, for video
crates/apps/        programs: arguments, printing, bindings; choose the adapter
  yonda-cli  yonda-ffi  yonda-bindgen
crates/rules/       the rules below, as a test
platforms/darwin/   Swift package. Only macOS applications are built.
  Sources/Shared/   YondaCore (generated bindings), YondaVideo and YondaAudio (codecs), YondaSupport
  Sources/macOS/    YondaHostKit (capture and input), YondaHostUI (sharing controls),
                    YondaViewerKit (viewer UI and playback) and three entry points
  Drivers/          YondaMicrophone, a plug-in for macOS's audio service. A trial.
docs/               vision.md (product goals), architecture.md (implementation),
                    platforms.md (products and proposals), streaming.md (measurements)
```

Decide the ring before writing. Would another platform make the same decision? Core. Does
one system or technology do it? Adapter, behind a core interface. Is it how someone asks
for it? Program.

## Working on a fork

- Use the [vision](docs/vision.md) to evaluate a proposal and the
  [change map](CONTRIBUTING.md#customizing-a-fork) to find existing code.
  Check the [current products](docs/platforms.md#implemented-on-macos)
  before relying on a proposed directory or interface.
- The full app composes both role kits and the sharing controls. The standalone
  host runs in Terminal without YondaHostUI. The standalone viewer uses the
  same viewer UI as the full app.
  Keep each kit usable without the other. Keep shared modules free of both.
- The CLI runs independently of the native viewer. When changing session
  behavior, identify which process owns the connection and what ends it.
  Keep portable decisions usable by callers without a graphical interface.
- Document existing behavior in a test before moving it. Separate refactoring
  from behavior changes. Report affected products, checks run and remaining
  manual checks. Do not edit generated bindings or release artifacts.

## The seams

Everything the core asks of a platform, a technology or a strategy is a trait, type or
function in `crates/core` with `Seam (kind):` in its documentation. To see all of them:

```bash
grep -rn "Seam (" crates/core
```

`docs/architecture.md` has the same list as a table, with the file each is declared in and
what answers it on macOS (type and file). A test keeps the table and the code the same, so
both can be trusted. To add a platform, answer the rows of kind *platform* and call the
rows of kind *entry*.

## Rules that a test enforces

`cargo test` fails, saying where and what to do instead, if:

- a core crate depends on anything but `serde`, `serde_json` and `yonda-protocol`;
- core code has a platform `cfg`, `libc`, `unsafe`, or `std::{os, env, fs, net, process}`;
- code under `yonda-host/src/pacing` asks for the time instead of being told it;
- an adapter depends on a program, or a program holds platform code.
- a public trait in the core has no `Seam (kind):` mark, or the table of seams in
  `docs/architecture.md` and the marks in the code do not name the same things.

On macOS, `Scripts/check-darwin.py` checks SwiftPM dependencies and local
imports. A path such as `YondaViewerKit -> Helper -> YondaHostKit` means the
viewer would pull in sharing code. Move composition to the app or extract
the part both roles actually need.

When a check fails, move the code to the right ring. Do not weaken the Rust
or Swift checks to make a change pass. A rule change gets its own commit
that explains why.

## Rules that nobody checks but you

- Prefer changing an adapter or a program. Change the core only when the decision belongs
  to every platform, and say so in the commit.
- If an adapter needs something the core has no interface for, add the interface first,
  as a separate commit, and bring every adapter along in it.
- A message or field added to `yonda-protocol` must not break an older host or client:
  unknown messages are skipped, new fields are optional.
- Update `docs/architecture.md` in the same commit when a seam, a setting, a command or a
  row of its tables changes.
- Discuss open design questions separately before changing defaults or public behavior.
- Do not tune pacing by trying it on a live session. Get a record with `yonda report`
  and play it back with `yonda replay` (docs/streaming.md).
- No host names, addresses or account names anywhere in the repository.
- New dependencies: none in the core; elsewhere only widely used, maintained ones.

## Commands

```bash
make check        # format, lint, test, check Windows and wasm if installed
make check-all    # macOS: app, native boundaries, Swift tests, loopback (replaces build/Yonda.app)
cargo run -p yonda-cli -- help
```

For a quick [native boundary check](CONTRIBUTING.md#native-module-checks)
without replacing the app, run `Scripts/build-apple.sh --bindings-only`
once per clean checkout or FFI change, then `Scripts/check-darwin.py`.

`make check-all` rebuilds and re-signs `build/Yonda.app`, disconnecting viewers
of that copy. Use the [snapshot procedure](CONTRIBUTING.md#before-you-commit)
to test a committed revision without replacing the development app.

`make` only names the scripts in `Scripts/`, which do the work. Formatting and lints are
`cargo fmt` and `cargo clippy`, which `make check` runs.

Commits: one thing each, conventional subject (`feat(scope): …`, `fix: …`, `refactor: …`,
`docs: …`, `test: …`), a body that says why.

## What a test cannot tell you

- Whether real windows are captured: that needs a permission a person grants. Say that it
  was not checked, or look at the running app.
- Whether a stream is paced well on a real connection. Say what was measured and on what.
