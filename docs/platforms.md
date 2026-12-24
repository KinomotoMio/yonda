# Applications across platforms

The **host** makes work available. The **client** reaches it. These roles
describe a particular operation. The same Mac can share a window, mirror
another machine's ports and run a CLI command at the same time.

Start with [what ships](#implemented-on-macos) for installation choices,
[the proposed design](#proposed-platform-design) for ownership decisions or
[the architecture](architecture.md) for the interfaces in the code. The
[vision](vision.md) explains why Yonda has both graphical and command-line
entry points.

## Implemented on macOS

Each arrow shows what a package includes. Installing a package starts
neither sharing nor a background client.

```mermaid
flowchart LR
    app["Full app · make app"] --> view["Native viewing and input"]
    app --> share["Window sharing"]
    app --> cli["yonda command and SSH helper"]
    host["Terminal host · make host"] --> share
    host --> cli
    viewer["Viewer · make viewer"] --> view
    command["CLI · make cli"] --> cli
```

The full app offers sharing settings, answers agents' calls and stays in the menu bar.
The standalone host runs in the foreground until stopped. It needs a
graphical session to share real windows. The standalone viewer needs no
local host process. The CLI can run on either side without a viewer.

| Task | Client side | Host side |
|---|---|---|
| Use native windows, up to two at once | Full app or Viewer | Full app with sharing enabled or running `YondaHost`, plus the SSH helper |
| Check frame delivery | `yonda window` counts frames without decoding them | Same window service and helper |
| Try a dev server from the client, in the app or a local browser | The app or Viewer while connected, or `yonda up` | SSH runs `yonda host watch` for port discovery. Window sharing can stay off. |
| Stop a dev server | **⋯** on its page, or `yonda stop` | SSH runs `yonda host stop`. Window sharing can stay off. |
| Send a file | A drop or paste into a window in the full app or Viewer, or `yonda drop` | For `yonda drop`, SSH and a shell suffice. To paste it in a window, that window has to be shared. |

For windows, SSH runs `yonda host attach` to reach the host service through
a local socket. This helper runs on the **host**. It has no dependency on a
viewer on the client machine.

The [Swift package](../platforms/darwin/Package.swift) composes the three native products.
Both viewers use [`ViewerWindow`](../platforms/darwin/Sources/macOS/YondaViewerKit/ViewerWindow.swift)
for their window and menu commands and [`ViewerView`](../platforms/darwin/Sources/macOS/YondaViewerKit/ViewerView.swift)
for what is running and what is chosen from it.
The full app supplies its sharing button through a view builder. The standalone
viewer leaves it empty. [`YondaHostUI`](../platforms/darwin/Sources/macOS/YondaHostUI/Sharing.swift)
provides the settings, permission prompts, button and menu to the full app.
The terminal host has no dependency on these controls. Both host products use
the same window provider and Rust server. The app manages them through
`HostService` and the terminal program uses `HostCommand`.

### What runs where

| Capability | macOS | Linux | Windows | iOS and Android |
|---|---|---|---|---|
| Client connection | System SSH via `yonda-unix` | Unix adapter available, unverified | No adapter | No client integration |
| Direct transport | QUIC via `yonda-direct` | Unverified | Unverified | iOS device and simulator builds only. Android unverified. |
| Discover host ports, stop a server | The kernel's network statistics, libproc | Missing | Missing | Outside the proposed viewer scope |
| Call a person and take the answer | CLI and full app, on one machine | CLI builds, unverified | Missing | Missing |
| Capture and control | ScreenCaptureKit and Accessibility | Missing | Missing | Outside the proposed viewer scope |
| Decode and display | VideoToolbox and AppKit | Missing | Missing | Missing |
| Sound | ScreenCaptureKit, AudioToolbox and AVFAudio, tested with a tone | Missing | Missing | Missing |
| End-to-end validation | Local SSH loopback with a test pattern | None | None | None |

Only macOS has a working application. The Windows and WebAssembly checks build
the three core crates. They exercise neither native APIs nor the platform
adapters. On ARM64 iOS device and simulator targets, the Rust FFI passes
`cargo check` and the four shared Swift modules compile against generated
headers. Linking a mobile app, opening a connection and displaying video on
iOS remain unverified. The [FFI entry points](../crates/apps/yonda-ffi/src/lib.rs) currently
use the Unix adapter to start a host or open a connection. Generating bindings
for another language would still leave that work to do.

## Proposed platform design

Keep the app and CLI independently useful. The app is where people interact
with windows. The CLI lets people and tools reach the same underlying
operations without opening a graphical interface. They can expose different
subsets of those operations.

A host can offer a service without offering a screen. For example, a server
without a graphical session could expose a selected dev server over SSH.
The local browser would then load the real page, with its own developer
tools. That path requires neither capture nor a video player. Support for a
new host still needs a working adapter and validation for that operation.

### Module dependencies

Share decisions in Rust. Share native controls within a platform when two
products need the same interaction. Each platform chooses its windowing,
accessibility, permissions, text input and graphics APIs.

Solid arrows show existing dependencies, grouped by responsibility. Dashed
arrows show ways a future platform could reuse the core. A native client only
needs the interfaces for its role. The CLI has no Swift dependency.

```mermaid
flowchart TB
    subgraph mac["macOS · Swift"]
        terminal["Terminal host"] --> host["YondaHostKit"]
        app["Full app"] --> host
        app --> controls["YondaHostUI"]
        controls --> host
        app --> viewer["YondaViewerKit"]
        standalone["Standalone viewer"] --> viewer
        host --> video["YondaVideo · YondaAudio"]
        viewer --> video
        host --> bridge["YondaCore · generated bindings"]
        controls --> bridge
        viewer --> bridge
        host --> support["YondaSupport"]
        viewer --> support
        support --> bridge
    end
    subgraph future["Proposed · other platforms"]
        native["Native UI, media and input"]
        adapter["Platform connections and services"]
        native -.-> adapter
    end
    subgraph rust["Rust"]
        ffi["yonda-ffi"]
        cli["yonda-cli"]
        unix["yonda-unix"]
        direct["yonda-direct · QUIC"]
        decisions["yonda-host<br/>yonda-client"]
        wire["yonda-protocol"]
        cli --> unix
        ffi --> unix
        cli --> decisions
        ffi --> decisions
        unix --> direct
        unix --> decisions
        direct --> decisions
        decisions --> wire
    end
    bridge --> ffi
    native -.->|language bindings| ffi
    adapter -.-> decisions
```

A Rust front end can call the core and its adapters directly. A front end in
another language can use bindings for the same operations. In either case the
program selects a working adapter. The core accepts data and calls interfaces
that the platform implements.

### Session lifetime

Today the native viewer owns its connection, and each CLI probe opens its
own. The following design would let more than one local tool inspect a
single stream. Live queries, visual history and a browser view of a native
window are proposals.

```mermaid
flowchart TB
    source["Host · selected window"] -->|one stream| owner["One client process<br/>Full app, Viewer or a running CLI"]
    owner -->|optional| display["Native view or local browser preview"]
    owner -->|if enabled| history["Bounded in-memory history"]
    owner --> facts["Read-only queries"]
    history --> facts
    facts --> diagnosis["Built-in diagnosis"]
    facts -->|authorized local IPC| agent["Separate CLI or coding agent"]
```

The process that opens a session owns its connection and optional history.
The UI can disappear while the owner is still running. Sharing a Rust
library between programs does not share their memory.

- **CLI alone.** A one-shot command can collect a sample and exit. To
  answer questions about the last few seconds, a client must already have
  been running and retaining that interval. A foreground CLI can do this
  without a viewer or a permanent daemon. Producing an image still requires
  a decoder that can run without a window.
- **An existing session.** An authorized caller in another process can ask
  the owner for observations over local interprocess communication (IPC).
  A second stream cannot recover the first stream's history. Within the
  owner the same queries can run directly.
- **Leaving.** Closing a preview releases that view. Ending the session
  releases the stream, clears its in-memory history and expires access.
  A new target or a reconnect must be distinguishable from the old stream.
  A deliberately exported file has its own lifetime.

A browser preview of a native window would show pixels from that session.
It would expose neither the remote app's document structure nor an
independent copy of its state. Use a forwarded port for an actual web page.

## State ownership

The rows below describe code in use today. The [viewer behavior](architecture.md#viewer-behavior)
section gives the exact rules, including when a late connection is discarded
and when resizing the viewer leads to a new capture request.

| Behavior | Current owner | Boundary for another platform |
|---|---|---|
| Connect, cancel, replace an attempt | [ViewerState](../crates/core/yonda-client/src/viewer.rs) tracks attempts. `WindowClient` carries the channel in both the viewer and CLI. | Tag each listener with its attempt. The caller schedules work and releases obsolete handles. |
| List, select and open a window | `ViewerState` owns the open and pending IDs. [RemoteWindow](../platforms/darwin/Sources/macOS/YondaViewerKit/RemoteWindow.swift) publishes the selection and [Listener](../platforms/darwin/Sources/macOS/YondaViewerKit/Listener.swift) delivers replies. | Keep enumeration on the host. Render the list, own focus and send requests on the client. |
| Explain a window channel disconnect | [WindowClient](../crates/core/yonda-client/src/window.rs) combines the transport result with channel evidence. The FFI carries the failure kind and text. | Supply transport evidence at its source. Keep OS status codes in the adapter and recovery controls in each UI. |
| Detect a stalled stream | `ViewerState::silent_seconds` evaluates the interval sampled by `Listener` on a timer in `Session`. | Supply elapsed time and the host's `steady` flag. An older host may simply be showing a static picture. |
| Rest while nobody looks | [Unseen](../platforms/darwin/Sources/macOS/YondaViewerKit/Unseen.swift) watches the window. The host's session stops sending and goes on afterwards. | Notice that the picture cannot be seen, and tell each new connection. |
| Explain a past interval | Host stream records and [CLI summaries](../crates/apps/yonda-cli/src/record_commands.rs) | Share event interpretation and coverage rules in Rust. Keep clocks, media buffers, decoding and export in adapters. |
| Request picture quality | [PicturePreset](../crates/core/yonda-client/src/picture.rs) chooses capture options and whether to resize. [Picture.swift](../platforms/darwin/Sources/macOS/YondaViewerKit/Picture.swift) maps saved preferences. | Supply available pixels and the delivered picture size. Keep display scale, storage and controls native. |
| Focus, composition and drawing | `VideoView`, AppKit and VideoToolbox | Keep views, pixel buffers, first responder and input methods on the device. |

For an example of testing the same transition on both sides of the bindings,
compare the [Rust tests](../crates/core/yonda-client/src/viewer.rs) with the
[Swift tests](../platforms/darwin/Tests/YondaViewerTests/SessionTests.swift).
Both deliver a late result from a superseded attempt. The Swift test also
checks that the old handle is released and the active host label stays intact.
The [native loopback](../platforms/darwin/Tests/YondaViewerTests/SessionLoopbackTests.swift)
exercises the session against a real transport using a generated picture.

### Control, video and input

Preserve these [current paths](architecture.md#a-window-from-one-machine-to-the-other)
when porting a viewer. The native boundary sits at the ends of each path.

| Path | Shared contract | Platform responsibility |
|---|---|---|
| Control | List, open and close over SSH. One active stream per window connection. Closing the stream leaves the host window open; closing that is [asked for on its own](architecture.md#closing-a-window-on-the-host). | Authenticate, reach the running host, enumerate accessible windows, close one as a person would and present the results. |
| Video | Encoded frames travel as QUIC datagrams when possible and through SSH otherwise. Rust handles assembly, pacing and loss feedback. | Capture, encode, decode and present frames. Report progress and decoder failures. |
| Sound | Opus packets of 20 ms travel as QUIC datagrams when possible and through SSH otherwise. Rust leaves silence out, takes the bits from the video and says when to play each packet. | Capture, encode, decode and play, asking for each packet when it is about to be needed. |
| Input | Pointer positions are fractions of the picture. Keys use USB HID usages. Composed text travels as text. Input and feedback use a direct stream or fall back to SSH. | Map native events, compose text, check permissions and deliver input on the host. |

The [wire format](../crates/core/yonda-protocol/src/attach.rs) is independent
of the generated language bindings. The window channel uses length-prefixed
control, video and sound frames over SSH. The [port feed](../crates/core/yonda-protocol/src/lib.rs)
uses one JSON object per line. Preserve protocol version 1 semantics during
refactors. Older peers must be able to skip unknown messages and omit new fields.

### Native source layout

The [Swift package](../platforms/darwin/Package.swift) builds three macOS
products. Shared code lives alongside the platform-specific integration.

```text
platforms/darwin/
  Package.swift
  Sources/
    Shared/      YondaCore (generated), YondaSupport, YondaVideo and YondaAudio
    macOS/       app entry points, hosting and viewing
  Drivers/       a plug-in for macOS's audio service, in C. A trial
  Tests/
```

Check new shared code against its intended targets. Keep AppKit, permission
prompts and the macOS window lifecycle in `macOS/`. The generated Swift
bindings can compile for another SDK while the packaged Rust framework
still contains only a macOS library.

## Adding a platform

1. Choose a first use case such as viewing a test pattern from an existing
   host. Identify the required rows in the [interface table](architecture.md#the-seams-what-the-core-asks-for).
2. Supply the connection and a `WindowObserver` for a viewer. Exercise SSH
   fallback before adding the direct path. A host that shares windows needs
   a `WindowProvider` and a way to pass connections to `serve`. Port discovery
   can be implemented independently.
3. Wire the adapter into the program. Expose just the needed operations
   through bindings if the native language requires them. Add a missing
   interface in a separate commit with its adapters and table entry.
4. Test the chosen operation against a released peer. For port mirroring,
   check service restarts, local port conflicts and cleanup on disconnect.
   For windows, check cancellation, reconnect, changing windows, composed
   input and recovery from a lost frame. Record which checks ran on the
   device, including denial of any required permission. Update the matrix
   with that evidence.

## Installation and diagnostics

The [installer](../Scripts/install.sh) owns files and links. It records a
component in `.yonda-install`, and which build of an app it put in
`~/Applications` in `.yonda-bundle`. It checks both, and link destinations,
before replacing anything. The app, host and CLI compete for one `yonda` link.
The viewer can coexist with any of them. A marker proves neither that a program
is running nor that an SSH session can find it.

### Proposed status query for people and agents

The interactive installer could lead with the full app and the CLI, with
Host and Viewer available for a single role. Keep all four explicit choices
for scripts. This changes how people choose a package, independently of
which packages are built.

Use the same local facts for menu annotations and a noninteractive status
query. For example, when the host owns the command link, offer to update it,
show the viewer as available and identify the conflict for the app and CLI.
Report managed components, link ownership and conflicts as separate fields.
Use stable field names and exit codes so callers can act without parsing
menu text. Keep inspection read-only, without downloads, prompts or launching
installed programs. Leave unmanaged paths alone. The installer has no such
status command today.

What works at the moment is another question, and `yonda doctor` answers it
for the machine it runs on: which `yonda` the PATH leads to, whether a call can
be saved, whether the agents' hooks find the command, whether the app is open,
and what macOS allows it. The app writes the last down itself
([what carries it](architecture.md#what-yonda-does-and-what-carries-each-thing)),
because macOS answers a command for its terminal. The command only looks.
What it could not see it reports as not checked, never as fine. With `--json`
each finding has a `check`, a `state` and a `fact` that stay the same from
version to version, and the exit status is 0 when nothing is wrong, 1 when
something is, 2 for wrong usage and 3 when something could not be checked.
Window sharing that is switched off is not a fault: pages and calls do without.
The [microphone on trial](architecture.md#a-microphone-for-the-programs-on-the-host)
is mentioned only where it is installed.

`yonda doctor <host>` runs the same command on the other machine over an SSH
connection of its own that may ask nothing, as the app's may not. It tells a
machine that cannot be reached from one where no `yonda` was found or one that
answers with a fault of its own. A helper that is not found over SSH does not
prove that the app is absent there. Neither form measures UDP or a stream.

A native view could present the same findings with controls of its own. There
is none today.

### Proposed session diagnostics

Start with a built-in diagnosis that needs no agent, browser or script
runtime. For a frozen picture, ask when frames arrived, which decode
attempts failed and whether the client can confirm presentation. If all
we know is that the host received [frame feedback](architecture.md#a-window-from-one-machine-to-the-other),
say so. The latest host record might describe a different client.

Keep visual history opt-in. Let the developer limit retention by time
and memory. Discard optional history before delaying playback. With image
history off, metrics can still explain a delivery gap.

Give the app, CLI and an authorized agent the same read-only queries for
the selected session and interval. Report gaps and expired history. Access
to metrics grants no access to pictures, input or exports.

An agent could compose these queries programmatically (Code Mode), for
example to find a burst of decoder failures and request just the frames
around it if permitted. This leaves the IPC protocol, cache format, web
player and script execution environment open.
