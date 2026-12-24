# Contributing to Yonda

The [vision](docs/vision.md) explains the developer workflow. Start a change
with the [build instructions](README.md#build-from-source) and the
[architecture diagram](docs/architecture.md#three-rings). Check
[what ships](docs/platforms.md#implemented-on-macos) before relying on a
proposed interface. [AGENTS.md](AGENTS.md) gives coding agents the same rules.

## Where to make a change

| Question | Location | Examples |
|---|---|---|
| Would every platform make the same decision? | Core in `crates/core` | Which ports to mirror, how to pace a stream, how to handle a missing frame |
| Does this implement a platform or technology interface? | Adapters in `crates/adapters` and `platforms/darwin/Sources` | OpenSSH, QUIC, screen capture, video codecs, input |
| How does someone ask Yonda to do something? | Programs in `crates/apps` and the Swift entry points | CLI arguments, output, Swift bindings, app controls |

Most changes belong in an adapter or a program. For a core change, explain in
the commit body why the decision applies to every platform. Keep the core
limited to `serde`, `serde_json` and `yonda-protocol`. Elsewhere, use maintained,
widely adopted dependencies and explain why they are needed.

The [interface table](docs/architecture.md#the-seams-what-the-core-asks-for)
lists each seam, where it is declared and which implementation supplies it on
macOS. To find the declarations in code, run `grep -rn "Seam (" crates/core`.
If a required interface is missing, introduce it in a separate commit and update
every affected adapter in that commit.

## Customizing a fork

Start from a behavior you can observe and identify every product that uses
it. The following entry points work for a contributor or a coding agent.

| Change | Start here | First check |
|---|---|---|
| Viewer window or toolbar in both apps | [ViewerView.swift](platforms/darwin/Sources/macOS/YondaViewerKit/ViewerView.swift) and [Home](platforms/darwin/Sources/macOS/YondaViewerKit/Home) | Build the full app and standalone viewer. Compare both windows, with something running and with nothing. |
| Yonda's colour, mark or icon | [Look.swift](platforms/darwin/Sources/macOS/YondaViewerKit/Look.swift) and [Yonda.icon](platforms/darwin/Icon/Yonda.icon) | The colour means that something needs the person: use it for nothing else. Look at both appearances, and at the icon at 16 points. |
| Window size or menu commands in both viewers | [ViewerWindow.swift](platforms/darwin/Sources/macOS/YondaViewerKit/ViewerWindow.swift) | Check the default size, menu shortcuts and full app sharing button. |
| Connection attempts or window selection | [ViewerState](crates/core/yonda-client/src/viewer.rs) and [RemoteWindow](platforms/darwin/Sources/macOS/YondaViewerKit/RemoteWindow.swift) | Run `cargo test -p yonda-client viewer` and the Swift `SessionTests`. Include a cancelled attempt and a pending replacement. |
| Viewer quality or resize behavior | [Pixel limits and rates](crates/core/yonda-client/src/picture.rs) and [ViewingSettings](platforms/darwin/Sources/macOS/YondaViewerKit/ViewingSettings.swift) | Run `cargo test -p yonda-client picture` and the Swift `PictureTests`. Cover saved settings and a host that sends a smaller picture. |
| Sharing controls in the full app | [Sharing.swift](platforms/darwin/Sources/macOS/YondaHostUI/Sharing.swift) | Check the settings, toolbar button and menu while sharing is on and off. |
| Window discovery on the host | [ScreenWindowProvider.swift](platforms/darwin/Sources/macOS/YondaHostKit/ScreenWindowProvider.swift) | Check the list with both host products. Record the permissions and Spaces used. |
| Window checks from the CLI | [window_commands.rs](crates/apps/yonda-cli/src/window_commands.rs) | Run the probe without opening a viewer. Frame counts confirm receipt only. |
| Stream metrics and their presentation | [Record measures](crates/core/yonda-protocol/src/record/digest.rs) and [CLI output](crates/apps/yonda-cli/src/record_commands.rs) | Compare summaries of the same saved record before and after the change. |
| What a call may say, or what its answer counts for | [Asking](crates/core/yonda-host/src/calls/asking.rs) and [Calls](crates/core/yonda-host/src/calls.rs) | Run `cargo test -p yonda-host calls`. |
| When an agent is reminded to call, or what it is told | [Away](crates/core/yonda-host/src/away.rs), when a client counts as [connected](crates/core/yonda-host/src/connection.rs), and the words in [the command](crates/apps/yonda-cli/src/hook.rs) | Run `cargo test -p yonda-host` and `cargo test -p yonda-cli`. Then try a real agent: the words decide whether it calls too often. |
| What a person hears of an agent that stopped or waits | [Notices](crates/core/yonda-host/src/notices.rs), and what is read from the event in [news](crates/apps/yonda-cli/src/hook/news.rs) | Run `cargo test -p yonda-host notices` and `cargo test -p yonda-cli hook`. |
| How a person answers a call | [CallWindow.swift](platforms/darwin/Sources/macOS/YondaViewerKit/Calls/CallWindow.swift) | Run the Swift `CallTests` and `LivePageTests`. Answer a call in the app, then ask again about the same page. |
| Which ports to mirror | [MirrorPolicy](crates/core/yonda-host/src/ports/policy.rs) | Run `cargo test -p yonda-host ports` with a fixture for the changed decision. |
| Installer selection or ownership | [install.sh](Scripts/install.sh) | Run the [installer tests](docs/distribution.md#installer-assets) on freshly prepared local packages. |

Keep app lifecycle and composition in the entry points. The two role kits
must work independently. For example, the full app supplies a sharing footer
to the viewer. The viewer can still build without hosting code. For session
changes, identify the process that opens the connection, what ends it and
what survives a disconnect. Decide [who owns each state transition](docs/platforms.md#state-ownership)
before introducing a new interface. A shared decision should be testable
without launching a viewer.

Capture the existing behavior in a regression test before moving it. Keep
observable behavior unchanged during a refactor. Put intentional behavior
changes in a separate commit. A useful handoff identifies the affected
products, checks that passed and any device or permission checks still open.

## Before you commit

Run the following from the repository root. The target installation is a
one-time step for each Rust toolchain.

```bash
rustup target add x86_64-pc-windows-msvc wasm32-unknown-unknown
make check
```

This runs formatting checks, Clippy, Rust tests and core builds for Windows
and WebAssembly. Locally, missing cross targets are skipped. The tests in
`crates/rules` check the dependency boundaries and the interface table. If one
fails, put the code in the correct layer. A rule change needs its own rationale
and commit.

On macOS, run `make check-all` for changes to the Apple code, FFI or streaming
path. **It replaces `build/Yonda.app` and disconnects viewers of that copy.**
It also runs the Swift tests and a loopback SSH test. One app shares a generated
pattern, another decodes it, and a click must change the expected part of the
picture.

To keep a development host running, use a clean snapshot of a committed
revision. This excludes local changes, generated files and private notes.
Place the snapshot in a visible directory under your home directory.
The loopback test starts a dev server in the snapshot. The default
[mirroring policy](README.md#which-ports-are-mirrored) skips temporary
directories outside your home, hidden paths and the Library directory.

```bash
snapshot=$(mktemp -d "$HOME/yonda-check.XXXXXXXX") &&
  git archive HEAD | tar -x -C "$snapshot" &&
  (cd "$snapshot" && make check-all && make host viewer cli)
```

[CI](.github/workflows/check.yml) installs both Rust targets, runs `make check`,
and builds and tests the Swift code on pull requests and pushes to `main`.
The loopback test runs locally.

### Translations

The app speaks English and simplified Chinese, whichever the system does. A phrase is
written in English where it is shown. Its translation goes into
[Localizable.strings](platforms/darwin/Localization/zh-Hans.lproj/Localizable.strings),
and `make check-all` says which are missing. After `swift build`, the
[check](Scripts/check-strings.py) also runs alone, in a few seconds. For another
language, add a folder beside that one and name it in `Scripts/build-apple.sh`. What the
host and `ssh` say about a problem is shown as they say it, in English.

### Native module checks

On macOS, `make check-all` and the Swift CI job run the same
[boundary checks](Scripts/check-darwin.py). To run them alone without
replacing the app, use the Swift build prerequisites and Python 3.9 or later.
Only the standard library is needed.

```bash
./Scripts/build-apple.sh --bindings-only
./Scripts/check-darwin.py
```

Regenerate the bindings on a clean checkout or after changing the FFI.
For a Swift-only edit, repeat the second command. SwiftPM supplies the
target graph and source list. The check asks the compiler for imports
with and without `DEBUG` on the current Mac. This can catch unrelated
local imports that happen to compile when all products build together.
Only the full app links the sharing controls. A dependency on
`YondaHostUI` through a helper also fails the standalone product checks.

The check also follows Swift dependencies out of `Sources/Shared`. When
iOS SDKs are available, it compiles the shared modules for ARM64 devices
and simulators using the generated C headers. A missing SDK skips that
target. These checks cover compilation only. A device build still needs
a matching Rust library, a platform adapter and runtime tests.

For a fork, a coding agent can read the current manifests as JSON. Cargo
lists workspace members and their declared dependencies. After generating
bindings, SwiftPM lists products, targets, dependencies and source files.
Both commands can include local paths in their output.

```bash
cargo metadata --locked --no-deps --format-version 1
swift package --package-path platforms/darwin describe --type json
```

If the check reports `YondaViewerKit -> Helper -> YondaHostKit`, the helper
has made the viewer depend on the host. Move the host-specific part into
the host kit and pass the result from the full app, or split the helper.
Keep new checks and their counterexamples together in a separate commit.

## Testing behavior

- Test decisions in the core by supplying time, data and fake implementations.
- The [native session test](platforms/darwin/Tests/YondaViewerTests/SessionLoopbackTests.swift)
  runs in `make check-all` after the integration script starts a temporary SSH
  server. Ordinary Swift runs skip that test. It exercises the same session
  as the graphical viewer in addition to the command-line video probe.
- For capture or input changes, check a real window with the required macOS
  permissions. Say which checks you ran and which remain unverified.
- For pacing changes, collect a [stream record](docs/streaming.md#the-record)
  with `yonda report` and use [replay](docs/streaming.md#playing-one-back).
  Do not tune a live session by eye. Describe the connection and measurements.
- Keep older clients and hosts working. Skip unknown messages and make new fields
  optional. To test a previous host, set `YONDA_REMOTE_BIN` to its CLI path
  when running `Scripts/integration-test.sh`.
- Test the [source release](docs/distribution.md#source-release) from a clean archive.
  For changes to optional binary packaging, use `make release` for local tests.
  Only `make notarize` sends products to Apple.

## Submitting a change

Keep each commit focused. Use a conventional subject such as `feat(direct): …`,
`fix: …`, `refactor: …`, `docs: …` or `test: …` and explain why in the body.
Update [architecture.md](docs/architecture.md) in the same commit when a seam,
command, setting or table entry changes.
Keep [platforms.md](docs/platforms.md) current as products and platform
support change. Revise the [vision](docs/vision.md) when the problem Yonda
solves or the principles guiding the product change.

- **New platform.** Choose a role and follow the [porting checklist](docs/platforms.md#adding-a-platform).
  Document compiled targets separately from tested capabilities.
- **New strategy.** Follow [Adding one](docs/streaming.md#adding-one). Document
  its source, parameters, trade-offs and known failure modes.
- **New feature.** Start with the [transport table](docs/architecture.md#what-yonda-does-and-what-carries-each-thing).
  Describe ordering, completeness and latency requirements before choosing a transport.
- **Open design questions.** Discuss the trade-off and evidence separately before
  changing defaults or public behavior.

Keep private host names, addresses and account names out of code, examples,
tests and issue attachments. Review performance records before sharing.
Raw traces can include proxy details, and viewer debug output can include key
events.

## Licensing

Yonda is available under either the [MIT License](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), at the recipient's choice. Submit code that
you have the right to contribute under both licenses. Identify any third-party
material, its source and the terms that apply to it in the pull request.

When updating dependencies, review the license files in the resulting packages.
Check that source links point to the versions in `Cargo.lock` and that notices
for bundled code are present, including any nested licenses.
