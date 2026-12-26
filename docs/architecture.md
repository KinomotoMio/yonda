# Architecture

Yonda runs the same Rust core in the CLI and the macOS applications. The core
decides what to share, how to handle viewer actions and how to respond to
network conditions. Adapters provide the SSH and QUIC connections, window
capture, video codecs and input handling.

This page describes the implementation. See [applications across platforms](platforms.md)
for the product split, platform coverage and proposed ports. Start with
[installation](../README.md#install), [contributing](../CONTRIBUTING.md) or
[streaming](streaming.md) for a specific task.

## Work continuity

On the host, the project, dev server and applications continue running
when a client disconnects. Closing a stream stops capture for that stream
and leaves the original window open. On the client, the viewer manages its
own window connection. Separately, `yonda up` keeps port forwards alive
while the command runs. Quitting the viewer does not stop that command.
A dev server ends from another machine only when somebody
[asks for it](#stopping-a-server).

See the [product vision](vision.md) for why these lifetimes matter.

## Three rings

An arrow means *depends on*. Both Rust programs call the core directly and
select adapters. The native products use the generated Swift bindings. The
`yonda-bindgen` build tool generates code and stays out of the running programs.

```mermaid
flowchart TB
    subgraph apps["Programs · Swift and crates/apps"]
        swift["macOS products<br/>YondaCore bindings"] --> ffi["yonda-ffi"]
        cli["yonda-cli"]
    end
    subgraph adapters["crates/adapters · system and transport"]
        unix["yonda-unix<br/>SSH, sockets, ports"]
        direct["yonda-direct<br/>QUIC"]
        unix --> direct
    end
    subgraph core["crates/core · portable decisions and data"]
        host["yonda-host<br/>ports · share · pacing · repair · records"]
        client["yonda-client<br/>mirroring · window channel · viewer state"]
        protocol["yonda-protocol<br/>messages, formats"]
        host --> protocol
        client --> protocol
    end
    apps --> adapters
    apps --> core
    adapters --> core
```

| Ring | What belongs here | Examples |
|---|---|---|
| **Core** in `crates/core` | Portable decisions, messages and the interfaces the core calls | Port selection, session protocol, pacing and loss repair |
| **Adapters** in `crates/adapters` and the native kits | Access to a system or technology | OpenSSH, Unix sockets, QUIC, ScreenCaptureKit, video codecs and input injection |
| **Programs** in `crates/apps` and the native entry points | Select adapters, compose products and present results | CLI arguments, FFI types, app lifecycle, settings and menus |

The `crates/rules` tests enforce Rust dependency boundaries and check the table below.
When the targets are installed, `make check` also builds the core for Windows and
WebAssembly. CI installs both targets.

## The seams: what the core asks for

A seam is not an idea; it is a line of code. Each is a trait, a type or a function of the
core, with `Seam (kind):` in its documentation, so that

```bash
grep -rn "Seam (" crates/core
```

lists every one. There are no others: this is the whole surface between the core and
everything else. The table below is the same list, and a test (`crates/rules`) fails when
the two differ, or when something named in the last column is not where the table says.

| Kind | What it is | Who writes one |
|---|---|---|
| platform | A trait the core calls. | Each platform, once. |
| technology | A trait or type for a way of carrying things. | Whoever brings the technology; platforms share it. |
| strategy | A trait with several implementations to choose from. | Anyone with a better way; it runs on every platform. |
| entry | A function of the core (or a trait it implements) that an adapter calls to hand something over. | Nobody: an adapter calls it. |

<!-- seams:begin -->
| Search for | Kind | Declared in | What the core asks for | On macOS it is |
|---|---|---|---|---|
| `PortSource` | platform | `crates/core/yonda-host/src/ports/mod.rs` | The listening ports and whose they are. | `LibprocPortSource` in `crates/adapters/yonda-unix/src/ports_macos.rs` |
| `MirrorPolicy::new` | entry | `crates/core/yonda-host/src/ports/policy.rs` | The user's home directory, and where the ports the system hands out begin. | `policy` in `crates/adapters/yonda-unix/src/ports.rs`, from `home_directory` and `ephemeral_start` in `crates/adapters/yonda-unix/src/system.rs` |
| `ProjectResolver::new` | entry | `crates/core/yonda-host/src/ports/project.rs` | What is at a path: nothing, a directory, or a file and its text. Finds the repository and, in a linked worktree, the branch. | `resolver` in `crates/adapters/yonda-unix/src/ports.rs` |
| `PortWatcher::new` | entry | `crates/core/yonda-host/src/ports/watcher.rs` | The three above, and the machine's name. | `watcher` in `crates/adapters/yonda-unix/src/ports.rs`, with `hostname` in `crates/adapters/yonda-unix/src/system.rs` |
| `Processes` | platform | `crates/core/yonda-host/src/ports/stopping.rs` | This user's processes: what led to each, what it listens on, which agent it is or was started by. Ending one. And whether anything answers on a port, whoever's it is. | `SystemProcesses` in `crates/adapters/yonda-unix/src/table_macos.rs` |
| `Stopping::new` | entry | `crates/core/yonda-host/src/ports/stopping.rs` | What `PortWatcher::new` asks for, and the processes. | `stop` in `crates/adapters/yonda-unix/src/ports.rs` |
| `CallStore` | platform | `crates/core/yonda-host/src/calls.rs` | Keeping calls and their answers, reading one answer's picture by call number. | `CallDirectory` in `crates/adapters/yonda-unix/src/calls.rs` (a directory for each call, only for this user) |
| `NoticeStore` | platform | `crates/core/yonda-host/src/notices.rs` | Keeping, for each conversation, that its agent stopped or waits. | `NoticeDirectory` in `crates/adapters/yonda-unix/src/notices.rs` (a file for each, only for this user) |
| `Connection::heard` | entry | `crates/core/yonda-host/src/connection.rs` | When a connected client gave a sign of life, by which it counts as connected or not. | `while_heard` in `crates/adapters/yonda-unix/src/connected.rs` |
| `Presence::new` | entry | `crates/core/yonda-host/src/away.rs` | Whether somebody is at the machine: connected to it from another device, being sent a window of it there, the screen locked. | `here` in `crates/adapters/yonda-unix/src/presence.rs` |
| `WindowProvider` | platform | `crates/core/yonda-host/src/share/mod.rs` | Listing windows, whether the screen is locked, bringing one to the front, capturing and encoding it and what sounds in it, injecting input, closing a window or quitting its application. | `ScreenWindowProvider` in `platforms/darwin/Sources/macOS/YondaHostKit/ScreenWindowProvider.swift`, through `ProviderBridge` in `crates/apps/yonda-ffi/src/lib.rs`, which answers for the lock itself, with `is_locked` in `crates/adapters/yonda-unix/src/presence.rs` |
| `FrameSink` | entry | `crates/core/yonda-host/src/share/mod.rs` | Each encoded frame, and each packet of sound, handed to the session. | called by `ScreenWindowProvider` in `platforms/darwin/Sources/macOS/YondaHostKit/ScreenWindowProvider.swift`, and for sound by `SoundCapture` in `platforms/darwin/Sources/macOS/YondaHostKit/SoundCapture.swift` |
| `serve` | entry | `crates/core/yonda-host/src/share/mod.rs` | Each client's connection, as a reader and a writer. | `AttachServer` in `crates/adapters/yonda-unix/src/attach.rs` (a socket that `sshd` leads to) |
| `Offers` | technology | `crates/core/yonda-host/src/share/direct.rs` | A second way to a client, on offer. | `Listener` in `crates/adapters/yonda-direct/src/lib.rs` |
| `Link` | technology | `crates/core/yonda-host/src/share/direct.rs` | One client's connection of that kind. | `Link` in `crates/adapters/yonda-direct/src/lib.rs` |
| `Pacer` | strategy | `crates/core/yonda-host/src/pacing/mod.rs` | How many bits and frames a second, and whether to send at all. | `Steps` in `crates/core/yonda-host/src/pacing/steps.rs` |
| `HostSettings::from_lookup` | entry | `crates/core/yonda-host/src/settings.rs` | Where named settings are found. | `host` in `crates/adapters/yonda-unix/src/settings.rs` (the environment) |
| `listen` | entry | `crates/core/yonda-host/src/trace.rs` | Where the trace goes. | `trace_to_file` in `crates/adapters/yonda-unix/src/settings.rs` |
| `PortForwarder` | platform | `crates/core/yonda-client/src/session.rs` | Making a host port reachable here. | `SshControl` in `crates/adapters/yonda-unix/src/ssh_control.rs` (the `ssh` program) |
| `WindowClient::over` | entry | `crates/core/yonda-client/src/window.rs` | The connection to the host, as a reader and a writer. | `over_system_ssh` in `crates/adapters/yonda-unix/src/connect.rs` |
| `ViewerState::after` | entry | `crates/core/yonda-client/src/viewer.rs` | Which attempt is current, which window was requested and which is open. | `next_viewer_state` in `crates/apps/yonda-ffi/src/viewer.rs` |
| `ViewerState::silent_seconds` | entry | `crates/core/yonda-client/src/viewer.rs` | Whether elapsed time without frames or statistics indicates a stall. | `viewer_silent_seconds` in `crates/apps/yonda-ffi/src/viewer.rs` |
| `PicturePreset::options` | entry | `crates/core/yonda-client/src/picture.rs` | Capture limits for a viewer preset, rate and available pixels. | `viewer_capture_options` in `crates/apps/yonda-ffi/src/picture.rs` |
| `PicturePreset::should_resize` | entry | `crates/core/yonda-client/src/picture.rs` | Whether a change of available space warrants another request. | `viewer_should_resize` in `crates/apps/yonda-ffi/src/picture.rs` |
| `same_window` | entry | `crates/core/yonda-client/src/several.rs` | A window as it was last listed and a new list, after the connection was lost. | `same_window` in `crates/apps/yonda-ffi/src/several.rs` |
| `background_bitrate` | entry | `crates/core/yonda-client/src/several.rs` | The foreground stream's target, actual rate and delay determine the other window's ceiling. | `background_bitrate` in `crates/apps/yonda-ffi/src/several.rs` |
| `heard_from` | entry | `crates/core/yonda-client/src/several.rs` | The windows that are open and which was used last, whenever that changes. Says which are heard. | `heard_from` in `crates/apps/yonda-ffi/src/several.rs` |
| `WindowObserver` | platform | `crates/core/yonda-client/src/window.rs` | Decoding and showing frames, receiving statistics and typed disconnects. | `Listener` in `platforms/darwin/Sources/macOS/YondaViewerKit/Listener.swift`, through `ObserverBridge` in `crates/apps/yonda-ffi/src/lib.rs` |
| `WindowClient::next_sound` | entry | `crates/core/yonda-client/src/window.rs` | The moment more sound can be played, which is answered with the next 20 ms of it. | `next_sound` in `crates/apps/yonda-ffi/src/lib.rs`, called by `SoundPlayer` in `platforms/darwin/Sources/macOS/YondaViewerKit/SoundPlayer.swift` |
| `Shortcut` | technology | `crates/core/yonda-client/src/window.rs` | A second way to the host. | `Direct` in `crates/adapters/yonda-direct/src/lib.rs` |
| `Connector` | technology | `crates/core/yonda-client/src/window.rs` | Taking the host up on its offer of one. | `connector` in `crates/adapters/yonda-direct/src/lib.rs` |
| `remote_name` | entry | `crates/core/yonda-client/src/drop.rs` | The local time, for the name of a dropped file, and which names are taken. | `send` in `crates/adapters/yonda-unix/src/drop.rs`, with `local` in `crates/adapters/yonda-unix/src/system.rs` |
| `ClientSettings::from_lookup` | entry | `crates/core/yonda-client/src/settings.rs` | Where named settings are found. | `client` in `crates/adapters/yonda-unix/src/settings.rs` (the environment) |
<!-- seams:end -->

`yonda-ffi` stands between the core and Swift: `ProviderBridge` and `ObserverBridge` forward the
callbacks used by the app. Some callbacks, including `WindowObserver::report`, are
available only to Rust clients.

## What a platform is made of

A platform can implement the *platform* rows and call the *entry* rows in
several languages. On macOS the Rust and Swift adapters work together.

| Part | Where | What it answers | Uses |
|---|---|---|---|
| Unix integration | `crates/adapters/yonda-unix` | `PortForwarder`, SSH setup, serving, settings and system values | OpenSSH, sockets, libc and the environment |
| macOS port discovery | `crates/adapters/yonda-unix/src/ports_macos.rs`, with `listeners_macos.rs` | `PortSource` | the kernel's network statistics and libproc |
| macOS processes | `crates/adapters/yonda-unix/src/table_macos.rs` | `Processes` | the same, `sysctl` and signals |
| Direct connection | `crates/adapters/yonda-direct` | `Offers`, `Link`, `Shortcut` and `Connector` | QUIC over UDP |
| Native window integration | `platforms/darwin/Sources/macOS/YondaHostKit`, `YondaViewerKit`, `YondaVideo` and `YondaAudio` | `WindowProvider` and `WindowObserver` through the FFI | ScreenCaptureKit, VideoToolbox, AudioToolbox, AVFAudio, CoreGraphics and AppKit |

See [platform coverage](platforms.md#what-runs-where) for the limits of each
implementation. Replaying a record requires no host connection.

## macOS build products

`make app` combines `YondaHostKit` and `YondaViewerKit` in `Yonda.app`.
`make viewer` uses the same viewer in `YondaViewer.app` with its own bundle ID.
`make host` builds `YondaHost`, a foreground Terminal program. It has no
window of its own. Sharing real windows still requires a graphical macOS
session and capture permission.

Both host products include the `yonda` command. SSH runs `yonda host attach`
as a separate process to reach the running window service. Port mirroring
uses `yonda host watch` independently of that service. `make cli` builds
the command alone with Cargo. It has no dependency on the native viewer.

In the [Swift package](../platforms/darwin/Package.swift), the two kits,
`YondaHostUI` and three entry points live under `Sources/macOS`.
Only the full app uses [the sharing controls](../platforms/darwin/Sources/macOS/YondaHostUI/Sharing.swift).
They take a host service from the app and leave its lifetime to the app
delegate. The two kits are independent.
Their common dependencies are `YondaVideo` and `YondaAudio` for codec work, `YondaSupport` for
arguments, errors and logging, and the generated `YondaCore` bindings.
These four modules live in `Sources/Shared`. `YondaSupport` uses
`YondaCore`. `YondaVideo` and `YondaAudio` have no local dependencies.
`YondaCore` links `yonda_coreFFI`, which contains the Rust static library.
The two kits share that library even in single-role products. The split
governs the native code each product uses, without promising that unused
Rust symbols have been stripped.

Both viewer entry points supply a session, and what is
[shown](../platforms/darwin/Sources/macOS/YondaViewerKit/Servers/Shown.swift), to the same
[window and commands](../platforms/darwin/Sources/macOS/YondaViewerKit/ViewerWindow.swift).
The [session](../platforms/darwin/Sources/macOS/YondaViewerKit/Session.swift)
is one host: what runs there, which windows it has, the shared clipboard, and what is done to
them. A [remote window](../platforms/darwin/Sources/macOS/YondaViewerKit/RemoteWindow.swift) is
what is shown of one of them, and owns its connection, picture, sound and input. The session has
one for the main window, and one for each window that has a window of its own here
([RemoteInWindow](../platforms/darwin/Sources/macOS/YondaViewerKit/RemoteInWindow.swift)). The
first one's connection also brings the list of windows and whether the
host is locked, and carries what is closed or quit there. When it ends, those and what the host
was given of the clipboard are forgotten. Its
[listener](../platforms/darwin/Sources/macOS/YondaViewerKit/Listener.swift)
serializes incoming events, decodes frames off the main thread and hands
updates to the main thread. The app delegates decide when to quit.

What is Yonda's own in the way the viewer looks is in
[Look](../platforms/darwin/Sources/macOS/YondaViewerKit/Look.swift): one colour, which
means that something needs the person, the mark, and the line they write in. The rest
is the system's.

Beside the windows, the session holds the host's
[dev servers](../platforms/darwin/Sources/macOS/YondaViewerKit/Servers/HostServers.swift),
over an `ssh` of their own that runs `yonda host watch`. Either is enough to
count as connected, so a host that does not share its windows still shows
what is running. This connection is made again when it is lost, and takes
the windows, and the one that was open, back with it. It holds the same
control socket as `yonda up`, so one user has one mirror for each host.
A server's page is shown in the place of a window, in the same
[page area](../platforms/darwin/Sources/macOS/YondaViewerKit/PageArea.swift) as a call's.
What a person has the other Mac stop, close or quit is kept in
[one place](../platforms/darwin/Sources/macOS/YondaViewerKit/Deeds.swift) for each Mac, by
the process or the window it was asked for: what they are asked first, what is going on, and
what came of it. Before a server is told to stop, its page in the window is closed, because
a server that ends properly waits for its connections. One that is open for a call is not.
A port that answers on this machine already is not taken: the app settles for
another one, the command says so and keeps trying.

## Viewer behavior

The macOS host [tracks window identities](../platforms/darwin/Sources/macOS/YondaHostKit/WindowCatalog.swift)
for the lifetime of sharing. Each refresh starts from current, eligible
ScreenCaptureKit windows. With Accessibility allowed, a window previously
listed under the same process and window ID keeps its place when the host
switches Spaces, even if Accessibility temporarily omits it. A previously
unseen offscreen window still needs to be known to Accessibility, by its number or else by its
frame, and so does one that was closed from afar and that its application keeps. Without
that permission the host lists only onscreen windows. A missing or ineligible
window leaves the list on the next successful refresh. Titles and sizes
always come from the new snapshot.

The [viewer state](../crates/core/yonda-client/src/viewer.rs) holds the
current attempt number and connection phase. A new attempt supersedes the
old one even when the destination stays the same. Cancellation invalidates
the attempt immediately. Swift discards a late handle and resumes its
callback queue with the listener detached. Only a reply from the host
moves the active attempt to the connected phase.

The same value tracks the open window and any pending replacement. A viewer
computes the next state before sending an open request. It skips duplicate
requests and adopts the change only if the write succeeds. The old picture
stays selected until a new one opens or the old stream closes. Closing the
old stream preserves a pending request. Ending the connection clears both.

Once per second the viewer samples the time since the most recent frame
or statistics report. With a window open, the core reports whole seconds
of silence starting at 2.5 seconds, and only for a host that has declared
periodic feedback. An older host can stay quiet on a static picture.

When the picture has been out of sight for three seconds, because its window is covered,
minimised, on another desktop or on a display that is off, the
[viewer](../platforms/darwin/Sources/macOS/YondaViewerKit/Unseen.swift) has the host
[rest](#a-window-from-one-machine-to-the-other), and has it go on as soon as the picture
can be seen again. The last picture stays meanwhile. This is said again to each new
connection. A host of version 0.2.0 does not know it and goes on sending.

The [picture policy](../crates/core/yonda-client/src/picture.rs) converts
viewer choices to capture options. Size, frame rate and bitrate are chosen
apart from each other: fitting the window (the default), full size, 1080p or
720p; at most 60 (the default), 30 or 15 frames a second; and a bitrate left
to the host (the default) or held at 1–50 Mbit/s. Only fit follows a resize.
The viewer asks again when the picture would come out more than 5% smaller,
or more than 5% larger and the host had more to give: the delivered picture
reached either previous limit within two pixels. Display scale, saved
preferences and the delay while a user resizes the window remain native.

On macOS the picture fills the viewer's window from side to side and the window
takes its shape (`ShapedWindow`), going back to its own size afterwards. The
picture's uppermost row goes on behind the toolbar (`PictureEdge`). Nothing is laid
over the picture.

A page has all of the window, on its own and in a call. What can be done with it is
on glass over its top (`PageBar`) that is seen when the page appears, withdraws, and
comes back while the pointer rests at the window's upper edge. The window has no
toolbar then, which would take the clicks at the page's top. In full screen the
system brings its title bar down at the same edge, along with the menu bar, and the
same buttons are in that instead of on glass. The reply to a call
gives way in the same manner: once the person uses the page it is small, and
`LivePage` finds it a place at the bottom where the page has nothing to use. Only a
page that scrolls, or has something to use all along its bottom, is told to keep
clear of it.

The pages belong to the app and not to a window
([Shown](../platforms/darwin/Sources/macOS/YondaViewerKit/Servers/Shown.swift)). Each is known by
its Mac, its port and the folder its server was started in, so that another project at the same
port, or the same port of another Mac, is another page with another picture, and another branch in
the same folder is not. A page goes once its server has left the list, unless a window shows it,
and all those of a Mac go when it is left. An interruption of the connection drops nothing.

While the host cannot be reached, what was known of it stands and is marked as out of date
([Outage](../platforms/darwin/Sources/macOS/YondaViewerKit/Servers/Outage.swift)): the servers until
it says again what is running, the windows until they are listed again. Neither can be stopped,
closed or quit meanwhile, and only a page that is here already can be opened. After a second and a
half, so that a blink of the network shows nothing, the cards are dimmed and one line says that the
host cannot be reached and is tried again; after half an hour, since when. A page stays as it was
left, in its window and in that of a call, and goes on when the host is back at the same address. At
another address here it is loaded again. The windows' connection may end before the servers hear
of the outage, so their list and the picture are kept for the same second and a half, and then only
if the servers' connection is being made again.

A page can have a window of its own (`PageWindow`), and is in one window at a time: the main one
goes home before the same web view is put into the new one, with what was written in it. What the
person is asked, and what came of it, is in the window they used last. The window says when its
page has stopped or its port serves another project, and shows it again once it is back. Closing
it keeps the page as leaving it does, but what it plays is paused, and nothing in it plays until it
is in a window again. The same goes for the main window, with which also goes what was still to be
opened in it. Leaving a Mac closes the windows of its pages, and none are
opened again at the next start.

A window or display of the host can have one too (`RemoteWindows`). Each runs a `yonda host attach`
of its own, as a further session of the ssh connection that the servers hold, so the host sees
clients that know nothing of each other, and 0.2.0 serves them as well. The core says
[how many](../crates/core/yonda-client/src/several.rs) are open at most, the main window's
included, which of them are heard, and which window is the same after the connection was lost. The
number comes from [measurements](streaming.md#several-windows-at-once). What is shared belongs to
the session: the list, the clipboard, whether sound is wanted, and closing and quitting, which go
over the first connection whichever window they are asked in. The picture, its size, whether it
rests, files on their way and what is held down belong to each.

For two visible pictures, `Session.shareBandwidth` takes the last used as the foreground.
The client core sets a [ceiling](streaming.md#several-windows-at-once) for the other from
the foreground's `Stats`. The client sends `Background` on that window's reliable channel
when the ceiling changes, including before opening a second stream. The host applies it
to automatic captures on that connection until cleared. Closing, covering or losing one
restores the other. A new connection starts without a ceiling. An older host skips the
message and an older viewer never sends it. No other viewer shares this decision.

A window whose connection is lost, the main one or one of its own, keeps its last picture,
dimmed, and takes nothing for the host; the main window's connection is made again after the
servers'. Once the host is there and has listed its windows, they are connected again one after
the other, the one used last at the end, since each comes to the front there. `same_window`
finds each by its number and application, or a display by its name. If it is not there, that is
said, and nothing like it is opened. A window that is closed there from here closes here too,
and one that closes by itself says so. If the host takes no further session, only the window
that asked for it says that.

A page that hands over a file, by a `download` link, an `attachment` or a kind that
cannot be shown, stays as it is, and the file is saved in the Downloads folder under
a name of its own ([PageDownloads](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/PageDownloads.swift)).
Only the page in front may do so. macOS's mark that a file came from elsewhere stays
on it. A download goes on when its window is closed.

An address that is itself such a file has no page to stay on. The window says so and
offers to save it. Nothing is saved because an agent named the address.

A page runs on the client, so the microphone it asks for is the one the person speaks
into. Only the page in front in the window that is used may ask, WebKit and macOS put the question, and
`LivePage.stopRecording` ends it when the person leaves the page, turns to another
version, answers the call or closes the window, and when something is said in the page's
place, such as that it has stopped. In a window that is covered, minimized or hidden it goes on, as
in a browser, and macOS shows that it does. The camera is refused.

When a window channel ends, [the client](../crates/core/yonda-client/src/window.rs)
sends the observer an optional `ConnectionFailure`. A local disconnect has
no failure. A transport diagnosis takes precedence over an incomplete last
frame. Without a transport diagnosis, a read error and a clean end of input
have distinct categories. What a host says before it greets the client, such
as that it is not sharing its windows, comes before all of these as `Refused`. That refusal, and
a permission that is missing on the host, carry a `code` beside their sentence
(`refusal` in [attach.rs](../crates/core/yonda-protocol/src/attach.rs)), since the sentence speaks
of *this Mac* and is read on another. The three sentences of 0.2.0 are recognized. The [SSH adapter](../crates/adapters/yonda-unix/src/connect.rs)
maps exit status 126 or 127 to `HelperUnavailable`. This says the remote command
could not be run. It cannot establish whether the app is installed.
Beside the category it says [what stood in the way](../crates/core/yonda-client/src/trouble.rs),
which [one place](../crates/adapters/yonda-unix/src/connect_failure.rs) reads from what `ssh` wrote,
for `yonda doctor` too. The first connection of the servers ends with the same and the last lines
of `ssh`. For the app a host that does not answer is given up on after ten seconds, unless the
person's own ssh settings name a time (`ssh -G` says so); the command line waits as `ssh` does.
A host that was reached before is tried again meanwhile, after 2, 5 and 10 seconds and then every
30, as long as what stands in the way may pass by itself. An unknown name counts as that too: without
a network no name is known. A key, a password or a missing helper is for a person to see to. After a
connection was lost the host is tried again whatever stands in the way, since at another place its
address may be that of another machine for a while. What a person has to see to is said meanwhile.
No sentence for a person is made in Rust, except by the command line for its own: the app's, with what
it offers to do, are in [Obstacle](../platforms/darwin/Sources/macOS/YondaViewerKit/Obstacle.swift).
It never runs a command for the person nor switches the check of a key off.
The category is local to the client and independent of the message shown
to the user. Existing observers in a fork need to accept the optional
failure record in place of a reason string and read its `message` field.

## Installation and updates

The [installer](distribution.md#installer-assets) runs on Apple silicon with macOS
26 or later. `Scripts/prepare-installer.sh` turns `Scripts/install.sh` into a
standalone script with a fixed release URL and SHA-256 hashes. Wrangler serves
that exact script at `/install`. GitHub Releases hosts the archives.

Choose `--app`, `--host`, `--viewer` or `--cli`, or use the terminal menu.
The script verifies one ZIP before extraction. With `--from-source` it verifies
the source ZIP and invokes the matching Make target instead. Each component
has its own directory under `~/.local/share/yonda/installs`, and links in
`~/.local/bin` expose commands to shells and SSH. An app is in `~/Applications`
itself, since macOS refuses notifications to one that is only linked from there.
Its directory holds a link to it, through which the `yonda` command finds the helper.
The app, host and CLI each provide the same command, so only one of the three
can manage that link. The viewer can coexist with any of them.

After selection the installer checks the component's `.yonda-install` marker
and the destinations of existing links. Reinstalling replaces the selected
component after validation. `--uninstall` removes its managed files and links
while leaving user settings intact.

`.yonda-bundle` records the code directory hash of the app that was installed.
An app is replaced or removed only if it has that hash and its signature is
intact, or if it is the link that the 0.1.0 installer made, which an upgrade
turns into the app itself. Any other app in `~/Applications` is left alone, and
so is a copy in `/Applications`: the installer says what to move and stops.
It also stops while the app is open, and never quits it.

One installer runs at a time: it holds a lock on `installs/.lock`, which the
system releases when it ends, however it ends. A change is prepared in
`installs/.work` and made with a few renames, the last of which takes
`.work/new` away. If that is still there when an installer ends or the next one
starts, whichever component it is for, the change is undone. So a killed install
leaves either the old state or the new one once any install has run again.
An app that was put there or opened in the meantime is not touched: the
installer stops and says where the earlier one is.
`--from-source` builds in a directory of its own, `installs/.build.*`, because
a build can outlive the installer. The next run removes it.

A running host also needs a helper that
the remote SSH command can find. See [troubleshooting](../README.md#connections-and-troubleshooting).

## Building and packaging

Ordinary builds use ad hoc signatures. The CLI relies on the system linker. For the
three Swift products and their bundled helpers, `Scripts/build-apple.sh`
passes `-` to `codesign` unless `YONDA_SIGN_IDENTITY` is set explicitly.
Source builds do not look up a certificate or require a notary profile.

The full app carries a [plug-in for macOS's audio service](../platforms/darwin/Drivers/YondaMicrophone/YondaMicrophone.c)
in its resources, built for the same processors, signed like it and with a version of its
own. It is a trial and does nothing there. `Scripts/check-microphone.sh`, a part of
`make check-all`, loads it into a process of its own and tries it without an audio device.

`Scripts/build-apple.sh` defaults to the full app. Its `--bindings-only`
mode prepares SwiftPM for development and CI. `make release` stages all four products
separately from the development app, using the version reported by `yonda version`.
`Scripts/package-apple.sh` archives only those products and verifies the extracted
copies before writing the [local test archives](distribution.md#local-test-archives).

`make notarize` uses the same staging process with hardened runtime and secure
timestamps. `Scripts/notarize-apple.sh` selects a valid Developer ID Application
identity (`YONDA_SIGN_IDENTITY` when supplied) and uses the keychain profile named
by `YONDA_NOTARY_PROFILE` to submit the extracted products together to Apple.
After acceptance the packager rebuilds the two app archives with stapled tickets,
checks the standalone executables online, and writes checksums for the final ZIPs
under `build/notarized/`. Local builds never submit to the notary service.

For both builds, `Scripts/package-licenses.py` adds the project licenses, Rust
standard library notices and third-party notices to each ZIP before checksums
are calculated. These files sit outside the signed products. The packager
checks that the existing archive members have the same contents after this step.

## What Yonda does, and what carries each thing

SSH authenticates the host and carries setup messages. The optional direct
connection carries latency-sensitive traffic once it is established.

| What | Carried by | Why that | State |
|---|---|---|---|
| Reaching the host, and knowing it is the right one | `ssh <host>` | OpenSSH uses the configured destination, host key checks and credentials. | works |
| Mirroring the host's dev servers | forwards on the SSH connection | A port is a byte stream, and every dev tool works through one. | works, in the app and with `yonda up` |
| Stopping a server | a command over the SSH connection, `yonda host stop` | Rare, and whoever asked waits to hear what came of it. | works (macOS hosts) |
| Dropping a file on the host, or pasting one there | the SSH connection, beside the window's channel | Rare, and has to arrive whole, while keys must not wait for it: it gets its name there only once all of it is. Its path follows the way input goes, on the clipboard, and then the keys that paste it. | works, in the app (up to 100 files and 200 MB) and with `yonda drop` |
| Listing, opening and closing windows, and whether the host is locked; the offer of a direct connection | the SSH connection | Rare, ordered, and has to arrive. | works |
| Closing a window on the host, quitting its application | the SSH connection, among the messages about windows | Rare, has to arrive, and the host program is the one that macOS allows to do it: a command over SSH has no such permission. | works (macOS hosts); real applications have yet to be tried |
| Video of a window | datagrams on a direct QUIC connection over UDP; inside SSH where UDP does not get through | A late picture is worth nothing, so nothing may wait for a lost packet. | works (macOS) |
| Input and client feedback about frame processing | a stream of the direct connection or SSH | Must arrive in order without queuing behind video. | works (macOS) |
| Other programs and agents using Yonda | the `yonda` command | `yonda host ports`, `yonda host stop`, `yonda strategies`, `yonda call`, `yonda calls` and `yonda doctor` print JSON with `--json`. | CLI only |
| An agent that needs the person, and their answer | files the agent's machine keeps for a week, under `~/.yonda/calls`. From another machine, `yonda host watch` lists calls, `yonda host picture` reads the still a question refers to, and `yonda host answer` takes the answer. | Neither has to be there while the other is. | works, on one machine or two |
| That an agent stopped, or asks or waits for a permission in its conversation | a file for each conversation under `~/.yonda/notices`, for half a day at most; to another machine, `yonda host watch` tells of them | It is told late or not at all without harm, and only the latest matters. | works, on one machine or two |
| What an open app says of itself: whether it shares windows, what macOS allows it | a file for each process under `~/.yonda/running`, written about once a minute, or every few seconds while something is not allowed, and removed when the app quits | Only the app can ask macOS about itself, and it listens on no socket while nothing is shared. | written by the full app, read by `yonda doctor` |
| Numeric stream records | a separate SSH connection, even during a stream | Fetch a complete record for [analysis and pacing replay](streaming.md#finding-out-why-a-stream-behaves-as-it-does). | works (command only) |
| The clipboard | the way input goes, both text and pictures up to 12 MB; of files only their paths, once they are on the host | It has to be there before the keys that paste it. It is sent when the person pastes, and comes back when they copy in the window; [what a program there copies by itself does not](../crates/core/yonda-host/src/share/copying.rs). | works (macOS) |
| Sound of a window | datagrams of the direct connection, with the packet before again where the path loses some; a frame of its own inside SSH otherwise | It has to be there within a tenth of a second or not at all. It does not wait behind pictures, and nothing is sent of silence. | works (macOS), tested with a tone; real applications have yet to be heard |

When a new thing is added, its row is decided first: what it needs from a connection
(ordered or not, whole or not, how late is too late) and which connection gives it that.

## A window, from one machine to the other

1. The viewer asks the platform's adapter for a host (`yonda-unix::connect`). It runs
   `yonda host attach` over SSH, which joins the connection to a socket only that user can
   reach on the host, where the sharing app listens (`yonda-unix::attach`). Each
   connection is handed to the core as a reader and a writer (`share::serve`).
2. The session says hello, and if it was given an `Offers`, offers a direct connection: a
   UDP port, the certificate it will present there, and a token. The client's `Connector`
   tries the address `ssh` connects to. If it gets through, the client has a `Shortcut`;
   if not, it tries again every so often, and everything stays inside SSH meanwhile.
3. The client asks for the windows, and opens one. The session makes a `Pacer` (the chosen
   strategy, or the default), asks the `WindowProvider` to start capturing at the pacer's
   rate, and tells the client what is coming. Then the window comes to the front there, unless
   the client had it open already and only asked for another size.
4. The provider captures and encodes, and hands each frame to its `FrameSink`. The session
   asks the pacer whether anything may be sent at all, sends the frame (over the `Link`, or
   as one frame inside SSH), and tells the pacer what was sent.
5. The client puts datagrams back together (`datagram::Assembler`) and hands frames to
   the `WindowObserver`. The [macOS viewer](../platforms/darwin/Sources/macOS/YondaViewerKit/Listener.swift)
   sends `shown` after attempting to decode a frame, even on failure. Drawing happens
   separately, so this feedback cannot confirm that a picture appeared on screen.
   A frame that cannot be completed is dropped along with frames that depend on it.
   The client reports missing pieces and asks for repair. The host normally sends
   a keyframe. With `ltr`, it can instead send
   a frame based on a long-term reference the client reported handing to the decoder.
   A decoder failure still calls for a keyframe.
6. The reports go to the pacer. When it wants another rate, the session tells the provider
   (`set_rate`) and the client (`Stats`).
7. What you do to the picture goes the other way as `Input`, over the shortcut when there
   is one, and the provider carries it out. When the window is closed, here or
   on the host, or the connection is lost, the session has the keys and buttons still held
   down come up and then stops the capture. They also come up when the client
   [falls silent](#who-is-connected), and then the capture goes on, since it may come back.
   On macOS keys go to the window in front, so the provider raises the right one first. It
   [finds it](../platforms/darwin/Sources/macOS/YondaHostKit/AccessibilityWindows.swift) by its
   number, with a call of macOS that is not documented. Without that call frame and title have
   to match together, and of two windows that look the same the first is raised.

8. A client that says nobody can see its picture (`Rest`) is sent none until it says that
   somebody can again, also of a window opened meanwhile. The capture goes on at one frame a
   second, since stopping it would let the host's screen sleep and lock, and starting it
   again would bring the window to the front there. `Stats` go on too, so the quiet is not
   taken for a lost connection, and the pacer sees a screen that does not change. Afterwards
   the stream goes on from a frame that builds on none that was left out.
9. A client that wants sound says so (`Hear`), and is told after each `Opened` whether it
   comes, or why not. The provider hands over every packet of 20 ms, and
   [the session](../crates/core/yonda-host/src/share/sound.rs) leaves silence out. A refusal or
   a failure costs the sound and nothing else. Sound goes on while the pictures rest. How its
   bits are [taken from the pictures'](streaming.md#sound) is decided there too. On macOS
   [a second capture](../platforms/darwin/Sources/macOS/YondaHostKit/SoundCapture.swift)
   beside the picture's gives the sound. ScreenCaptureKit knows it by application: a window
   brings all of its application's, and a display that of every application on that Mac but
   Yonda, which would send around what it plays. What plays in a helper process may be
   missing from a window. The viewer says what the person chose once for each connection,
   and shows its button only when the host has answered.

The core coordinates negotiation, pacing and repair. Adapters establish
connections and handle capture, playback and input on each platform.

## Closing a window on the host

Closing a stream leaves the window open. To close the window itself, or quit its application, a
client asks for it (`Act`), with one of the words the host listed with that window (`deeds`) and
the application the person saw it belong to. The session does this beside everything else, one at a
time for each connection, and answers what came of it (`Acted`) within a few seconds. Nothing is
offered or done while the host is locked. A host of version 0.2.0 offers nothing and is never asked.

[On macOS](../platforms/darwin/Sources/macOS/YondaHostKit/WindowDeeds.swift) it needs Accessibility,
and is done as a person would: with the window's close button, or with Quit in the application's
menu, which is found by its key and never in the Apple menu. So an application can ask first, and
then that is the answer. Nothing is forced, and nothing comes to the front. In a window with tabs
one tab closes, and the next is a window with another number.

Before anything is touched, the window has to be the one that was seen and be offered the same
now. Quitting is not offered for the Finder, for Yonda, for a program without a place in the Dock,
nor for an application with a system extension: that is a VPN or the like, and may be the only way
to that machine. Where an agent is at work in the application the answer is its name, unless the
client says that the person knows. The processes are looked at in that moment, so an agent that is
busy counts as well. They do not say in which window it works, and what runs in a terminal
multiplexer is not found.

A few seconds are not always enough. An application that takes longer is answered to be there
still, and the app asks for the list once more. If no answer comes, or the connection ends, it says
that the outcome is not known yet, never that nothing happened: what was asked for goes on there.

A closed window is recognised by two signs: the application no longer lists it, and it no longer
answers. The first alone is also true when the host changes desktop. Each time leaves a line in the
system's log, with the application and what came of it, and no title.

## Who is connected

A client is connected to a host for as long as the `yonda host watch` it started there over SSH
runs, for the app as for `yonda up`. That command says so to the other programs of the user with
a [lock on a file](../crates/adapters/yonda-unix/src/marks.rs) under `~/.yonda/connected`. The
system lets go of it however the command ends, so nobody stays connected by a crash. Run on the
machine itself, the command says nothing of the kind.

A laptop whose lid was closed, or that lost its network, does not end its connection, and the
host may take minutes to notice. So the client writes a line to the command every five seconds,
and the core ([`Connection`](../crates/core/yonda-host/src/connection.rs)) no longer counts a
client that has been silent for thirty. The command then lets go of the lock, and takes one again
when it hears the client. The host says in its greeting that it listens. Version 0.2.0 does not,
and is sent nothing. A client of that version says nothing, and counts while the command runs.

The window channel has the same rule for whether a window is looked at. There the sign is a
message of its own (`here`), which version 0.2.0 skips like any it does not know. Anything else
such a client says counts as well, so a person who is back after a silence counts at once.

### Where an alert appears

A watch greeting with the optional `notify` field offers delivery selection. The full
app then includes one newline-delimited `ViewerActivity` record in each heartbeat. A viewer
reports an installation ID, display name, availability, and the ages in seconds of local
activity and interaction with the remote window. No keystrokes, pointer locations or
window titles travel in this record. The command and standalone viewer keep sending
empty heartbeats and never take over delivery. Older hosts and viewers keep their old
behavior, so mixed versions may show a banner on more than one Mac.

Each SSH watch publishes its record under `~/.yonda/viewers/` with a lock held while live.
The host app and watches apply the same [selection](../crates/core/yonda-host/src/attention.rs)
to those records. Automatic delivery prefers recent remote input (two minutes), then
the most recently used available viewer. Locked viewers and viewers that report denied
notifications are ineligible. Ties break by device and connection. With no eligible viewer
the host takes over. The person can also pick the host, one viewer (falling back to the
host if unavailable), or all devices. A subsequent `notify` on a ping says whether to
present banners on that viewer. The lists of questions and notices still reach every
viewer. Selection refreshes asynchronously, so the handoff is not atomic across Macs.

The host app saves reminder mode, destination and the selected label in `~/.yonda/alerts.json`
under the usual state directory. Each device keeps its own filters for stops, waits and
muted projects in app defaults. These filters leave calls alone. A waiting call can alert a
new recipient, while previous status notices stay quiet on a change of recipient.

## Finding the servers

`yonda host watch` looks every second at what listens on the Mac. It must not do that with
libproc alone, as `lsof` does. To tell what a socket is, libproc takes hold of it in the process
that has it open, and if that process closes it at the same moment, macOS ends the socket for
everyone who has it. A program has a copy of every socket that is open where it was started until
it runs, so any connection of any program could end, the one of `sshd` to the person included.

So the [sockets are read](../crates/adapters/yonda-unix/src/listeners_macos.rs) from the kernel's
network statistics, as `nettop` shows them, which know nothing of descriptors. (The table that
`netstat` reads would do as well, but macOS 27.3 shows a program only its own sockets there.) They
name the process that last used a socket, not all that have it open. For that, libproc is asked:

- when a listening socket is first seen, the process that last used it, that one's parent, and its
  children once they are a second old, and further from each that has the socket too. Its sockets
  are looked at up to the one that is meant, beginning with the descriptor the others have;
- a new child of such a process, once, when it is a second old;
- where the parent does not have the socket or has ended, the other children of the same program,
  as workers are whose master let go of it. Only the descriptor of the same number is looked at;
- a process again if it has let go of the socket, or uses one that it did not have;
- those that share a socket with another, every ten seconds: the number of a descriptor that was
  closed goes to the next one opened, and nothing else tells the two apart;
- if whoever last used the socket is gone and nobody near is known to have it, every process of
  this user, once.

While nothing changes nothing is asked about a server of one process. Workers that were handed the
socket under different numbers by a master that let go of it are not all found. What is left of
the danger is that one of these single looks, of some microseconds, meets a process that closes a
socket another goes on using, as a server does that starts a process for each connection. A command such as `yonda host ports` or
`yonda host stop` remembers nothing from before, and asks anew about all that listens.

The messages of the statistics are in no header of the SDK. Descriptions of the two lengths known,
of macOS 26 and 27, are read. If they are refused or have another, every socket of every process
is looked at each time, as before, but not of a process less than a second old, in which copies are
usually found. A socket that `launchd` opened for a program, or another user's process for one of
this user, may not be found before the program uses it, or not at all on macOS 27.

## Stopping a server

`yonda stop <host> <port>` runs `yonda host stop` there, over the connection there is. It ends
what `lsof` and `kill` would, with less to get wrong, and gives nobody a new power: whoever can
connect over SSH can end any process of that user already. Nor does it hold back an agent on the
host, which can start the server again.

A server is a tree of processes. [The core](../crates/core/yonda-host/src/ports/tree.rs) goes up
from the one that listens for as long as each was started for this server alone, and ends the
topmost and all below, that one first: if only the listener ends, npm or a watcher starts it
again. It goes no further than the process group, and stops below a process with something else to
look after, an application, what a person types into, such as an editor in a terminal or the
prompt of Python, and the agent that started the server. Every process of the same program that
listens on the port for the same project counts as this server, also where nothing leads from one
to the other any more, as with workers whose master was killed.

[Before anything is touched](../crates/core/yonda-host/src/ports/stopping.rs) it has to be the
process that was seen, by its number and the time it was started; one that the mirroring policy
offers for what it is, and not only because a call names its page; not one the command itself runs
in; not another user's, of whose processes it only knows that the port answers; and not one with
an agent at work inside, such as a terminal in the browser, or with an editor open there. What
came of it is then looked at for up to seven seconds in all. If the connection is lost meanwhile
the host goes on, the command fails after a quarter of a minute, and the next list of ports tells.

A port in that list has `started` only if its server would be stopped, and `agent` if an agent
started it. Which conversation it was is read from the variables of the process and goes nowhere.
A host of version 0.2.0 knows neither the fields nor the command, and the client says so.

What to expect:

- A launcher that looks after something else as well, as `concurrently` and `wrangler` do, is left
  alone. It may start the server again, which is said if it does so within five seconds, or end the
  rest, which is said too.
- A script that started the server and nothing else ends with it, whatever else it had in mind: a
  test that starts one and then works by itself looks the same as a launcher.
- A launcher that was told to end and does not, as a script with a trap, counts as a server that has
  not stopped. Once the port is closed `--force` has nothing to find it by; it does while the
  server is up.
- A server that ends properly may wait for its open connections, a page in a browser among them.
  If it takes no new ones meanwhile, it counts as closed, though its process is still there. If it
  does, it counts as not stopped yet.
- `--force` leaves a server no time: a database may lose what it has not written.
- An agent is known by the name of its program or by the variables it sets. One that Yonda does
  not know, and that has run nothing yet, is not noticed.

## A call, from an agent to the person

An agent that has Yonda's hook knows of calls without being told by the person. When a
session starts, `yonda hook` says in a few words that there are calls. When the agent is
about to stop, the core ([`may_be_called`](../crates/core/yonda-host/src/away.rs)) decides
whether to remind it once that it can call about what only the person can settle.
The default is while [connected](#who-is-connected) from another device. The person can
choose always or never in Notifications. Streaming a window or display does not imply
that the conversation is visible. A waiting call in the conversation or project, or one
set aside in the past hour, still suppresses the reminder. A page the project
serves is named to it, and is no condition. Both agents it is for, Claude Code and Codex, hand a
hook the same event and understand the same reply. It never keeps an agent from stopping because
something went wrong in it.

People take hours to answer, and an agent does not wait that long. Claude Code is woken when
a command it left running ends, so there `yonda call` waits. Codex is not. There the hook
waits in the agent's place: it finds the calls of the conversation that is stopping
([`unheard`](../crates/core/yonda-host/src/calls.rs)), holds the agent until one is answered,
and hands it the answer as what to do next. That costs the agent nothing meanwhile, and shows
the conversation as busy. Which of the two an agent is shows in the event: Claude Code lists
the commands it left running. An agent is held up for a call once. If the hook is ended
without an answer, the person has gone on some other way.

1. An agent runs `yonda call "<what it needs>" --task "<what it was asked to do>"`. That
   sentence is all a call has to have. It may bring background, answers to choose from, a page
   (then the command checks that something listens at its port), elements of it to look at,
   versions of it to choose from, or the name of an application. It may want an answer, the
   person's hands, or nothing at all. The core holds it to what is read at a glance
   ([`Ask`](../crates/core/yonda-host/src/calls/asking.rs)) and makes the call
   ([`Calls`](../crates/core/yonda-host/src/calls.rs)). An earlier question still waiting
   gives way only within the same agent and conversation, for the same port and path or,
   without a page, the same question. Calls without an identified agent or session still
   share the original anonymous group. Page windows, drafts and notification routing
   keep conversations separate even when they use the same server. Which agent it is, and which conversation of
   its own, the core tells by the variables Codex and Claude Code set for their commands. The
   person reads the agent and the task above the question.
2. The call is written under `~/.yonda/calls`, in a directory of its own that only the
   same user can open. No service takes part. The window service listens only while
   windows are shared, and a machine without a desktop can make a call too.
3. The command opens the app it came with, behind other windows, and looks once every
   half second for an answer. If it is ended first, `yonda calls <number> --wait` goes on.
4. The [app](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/Calls.swift) looks at
   the same files once a second. It notifies the person, unless they are working in the
   window for that page already. What needs no page can be answered in the notification.
5. The [window](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/CallWindow.swift)
   shows the running page in a web view, with the question and the answer under it. If
   the port has stopped, or serves another project by now, it says so in place of the page.
6. While the person points, a view over the page takes the pointer, so pointing at a
   button does not press it. A script in a world of its own says what is at a point. It
   changes nothing in the page.
7. The answer and any picture are written beside the call. The core refuses an
   answer that says nothing, a choice that was not offered, and a plain yes to a question
   without a page: “Delete it, or keep it?” has none. The command prints the answer
   and notes that it was read. Calls are removed a week after they were made.

*Not now* is not an answer. The call goes on waiting, and `later` beside it says when the
person is to be told of it again: after an hour, unless they say how long. What they were
only told keeps no agent from stopping; if they have something to say to it, the agent hears
that when it next stops. One that has stopped already is not woken for it, and the app says so.

A call without a page has a [small window](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/AskView.swift)
of its own, known by the number of the call; one that replaced it appears in the same window.
Closing it answers nothing, except that a call that only tells something has then been seen.
A host too old to know *not now* is not told of it; this Mac then remembers.

In the window of a page, a [script](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/PageScript.swift)
finds the places an agent marked and tells where they are while the page scrolls, changes or
draws itself again. It runs in a world of its own and changes nothing in the page but how far it
is scrolled. The lines and notes are [drawn by the app](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/Marking.swift)
over the page, and leave it the pointer. A selector means the first element that can be seen: a
page may have one for narrow windows and one for wide. A place that was in none of the pages is
said to be missing, to the person and in the answer; one that was there and went is not. What is
said to several places is [one answer](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/Walk.swift),
with a place passed over marked as such. Where there is an option or a version to pick, or
something to do, the places are only shown and the call is answered as a whole. All versions of a
page [run at once](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/CallPages.swift), and
the one turned to is scrolled as far as the one before it.

For a call with `--window`, the person can freeze one window of the named application.
The full app supplies [local windows](../platforms/darwin/Sources/macOS/YondaHostKit/LocalWindow.swift)
to the viewer. ScreenCaptureKit captures only the chosen window, after checking its owner again.
For a remote window, the viewer takes its last decoded frame at stream resolution. It waits for
the new window's first frame after a switch and excludes whole displays. The [preview](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/WindowReplyView.swift)
receives the gesture in its own window. It borrows the viewer's picture sizing and the page's
glass bar and reply controls. The top bar withdraws and the bottom edge of the picture
continues behind the reply, leaving the last row in reach. Asking to point again brings
back the same preview for that call. Only a random ID goes to the window system. The
viewer keeps the still in memory until the person sends or closes the window.

The [reply](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/WindowPicture.swift) belongs to
the original call number and machine. A replacement question cannot inherit it. The same mark
is drawn into the PNG and described in the optional `windowPicture` field of the answer.
`width` and `height` are image pixels. The optional `mark` gives `x`, `y`, `width` and `height`
from the top left, with a single pixel for a point. The host checks that the mark fits and that
the answer includes a picture. The existing `picture` path remains usable by older readers.
Page selectors still travel in `pointed`.

An agent can point back with `yonda call "Here?" --on 14 --at 860,320`. With four numbers
the last two give the width and height of a box. The [host](../crates/core/yonda-host/src/calls/pictures.rs)
checks that call 14 has a window picture, that its agent and session match, and that the
mark fits. As with replacement, callers without an agent or session share one anonymous
conversation. A change of task description is fine. An answer already read still counts.
Asking about a later reply resolves to the same original. Its week starts with the first call.

The optional `onPicture` in the new call carries the original number, time, application,
dimensions and the agent's mark. Neither a path nor the PNG travels in that field. The
viewer asks for the PNG on opening the question, locally or with `yonda host picture <number>`
over SSH. The number names the **waiting question**. The host resolves and rechecks its
source and reads only that answer's picture (up to 128 MiB). The viewer draws the new mark
over the still. A correction uses `windowPicture` with the original dimensions and a new mark,
without another image. Text alone needs neither. An older viewer can read the question but
will miss the mark, so use a viewer that understands `onPicture` on the answering Mac.

On macOS, a notification about a picture opens the [picture window](../platforms/darwin/Sources/macOS/YondaViewerKit/Calls/PictureCallView.swift)
before offering a reply. The viewer checks the destination again after loading and
checks the PNG dimensions before decoding (up to 64 megapixels, counted in powers of two).
The agent's blue ring and the person's new orange mark stay in the viewer. Opening the
picture requires neither the original application nor capture permission.

The person may be at another machine. While it is connected, the `yonda host watch` that
tells it of the ports here tells it of the calls too: those that wait, the latest for
each conversation and port, and the latest few without a page. A page somebody is called to is offered whatever the mirroring policy makes of
its server. The answer goes back over the same connection to `yonda host answer`, which
keeps it as if it had been given here; *not now* goes to `yonda host later`. Whoever answers first, here or there, has answered.

Version 0.2.0 needs every call it reads to have a page, and knows three verdicts; over
anything else it loses the whole message, or takes a file for no call. So calls without a page
travel as `asks`, beside `calls` in the same message, no verdict is added, and what else an
answer says is in fields of its own. An older app is told of the calls it can show, with their
question and page, and hears nothing of the others. `yonda host later` is unknown to an older
host. A [test](../crates/core/yonda-protocol/tests/version_0_2_0.rs) holds what is written
here against the shapes that version reads, and the reverse. A newer version's addition to a
list costs this one only that entry.

An answer is what the person said, not proof of who said it: any program of the same user
can write these files, the agent included. A system that acts on an approval has to
establish by its own means who gave it.

## A notice, that an agent stopped or waits

An agent's own prompts stay as they are. A notice only passes on, to a person who is not
looking, that an agent stopped, asks something with options, or waits for a permission. It
expects nothing, and nothing in Yonda answers, allows or denies on the person's behalf.

[`Notices`](../crates/core/yonda-host/src/notices.rs) keeps at most one for each
conversation, made by [`yonda hook`](../crates/apps/yonda-cli/src/hook.rs). A newer one
takes its place, and it is taken back when the conversation goes on, as far as the agent's
hooks say so, or after half a day. That the person has answered or allowed shows once the tool
the agent waited with was used (`PostToolUse`). An agent may use others beside it: one that ends
within ten seconds of the question says nothing. Who waited is kept with a notice, since an agent
that a conversation has at work may wait for a permission while the conversation itself goes on
or stops. That its transcript grows is no sign of that: Claude Code
adds to it minutes after it stopped. When an agent is reminded to
call, what it said before that is held, and told when it stops again in the same turn: what it
says after a reminder is no news. An agent that stops while a call it made waits, or right after it told
the person something with one, is not told of as well; nor is one that others still work for,
or that the hook gives an answer to go on with. No notice is made of an agent that another one started, which shows in
the variables its hook is given, or of one started to run without a person. Such an agent is not
reminded to call either: whoever started it reads its last words.

Of a permission the words say what the agent says it is for. Without that they name the program
or the site only: a command or an address may hold a key, and a notice is kept, sent on and shown
on a locked screen.

A notice names the application the agent runs in. The hook finds it among the processes that
led to it ([`around_this`](../crates/adapters/yonda-unix/src/app.rs)). In a terminal
multiplexer there is none to find. That Claude Code asks with options is known from the tool
it uses for it (`PreToolUse`), that either agent waits for a permission from
`PermissionRequest`. The hook replies to neither. Which question Codex asks in its own way is
not known here. Whether the person sees for themselves what a notice tells
the core decides from the application in front: theirs is the screen here unless it is locked or
they are connected from another device. How long nothing was touched counts for neither.

On this machine an app reads the same files. To another one the `yonda host watch` that
tells of ports and calls tells of these, in a message of its own that version 0.2.0 skips. It
says at first also that there are none, since the app shows those of an interrupted connection
until it hears otherwise.
They are as private as that connection: the agent's last words are in them.

[`AgentNews`](../platforms/darwin/Sources/macOS/YondaViewerKit/Agents/AgentNews.swift) decides
what of it a person hears in the app: each notice once, also over a restart; what comes within
three seconds as one; nothing of a muted project, nor of an agent whose application is in front
of them. For another machine that is the application whose window of it they are in; in the
picture of a whole display it is not known. A notice whose application they have been in for
three seconds is taken back. Following one brings that application to the front here, or opens
its window from the other machine, the one with the project in its title if there are several.

## A microphone for the programs on the host

A trial, of which only the first part is there. Programs on a Mac can be given another
microphone only by a plug-in that macOS's audio service loads from
`/Library/Audio/Plug-Ins/HAL`. Yonda has [one](../platforms/darwin/Drivers/YondaMicrophone/YondaMicrophone.c)
with two devices: `Yonda`, the microphone, and one that is not listed, into which the app is to
play what somebody says at the client. Nothing plays into it yet, so it is silent. Whether
macOS loads it with an ad hoc signature has not been tried.

The full app carries the plug-in and does nothing with it. A person installs it on the host:

```bash
sudo /Applications/Yonda.app/Contents/Helpers/yonda microphone install
sudo /Applications/Yonda.app/Contents/Helpers/yonda microphone remove
```

| What | Where | Taken away by |
|---|---|---|
| The plug-in, `YondaMicrophone.driver`, owned by root | `/Library/Audio/Plug-Ins/HAL` | `yonda microphone remove`, or by hand, and then a restart of the Mac |

Nothing else is installed, and [the command](../crates/adapters/yonda-unix/src/microphone.rs)
writes nowhere else, also not under `~/.yonda`. It copies the plug-in to that folder under
another name, gives it to root, checks the signature and the identifier of that copy, and
renames it into place. It then ends `coreaudiod`, which macOS starts again, so all sound stops
for a moment. If the microphone does not appear within ten seconds, the plug-in is removed, a
version that macOS showed before is put back, and the audio service restarted once more. A
plug-in marked as downloaded is refused. Uninstalling Yonda leaves the plug-in, so remove it
first. Where the same version is installed and shown, `install` changes nothing.
`yonda microphone status` says what is there, and needs no administrator.

No program is switched to this microphone, and the default one stays as it is.

## Settings

Set these variables in the environment of the relevant process before launch.
The Unix adapter reads connection and host settings in `settings.rs` and
resolves state paths in `system.rs`. The Swift app reads `YONDA_DEBUG` in
`YondaSupport`.

| Variable | Side | What it does |
|---|---|---|
| `YONDA_PACING` | host | A pacing strategy by name, with what is set on it: `steps:start=1000000`. |
| `YONDA_TRANSPORT` | host | A transport strategy the same way: `bbr`, or `none` to leave it all to the pacer. |
| `YONDA_REPAIR` | host | Selects `ltr` recovery using a long-term reference frame, the default, or `keyframe` recovery. |
| `YONDA_DIRECT=off` | either side | Keeps video, input and feedback inside SSH. |
| `YONDA_TRACE=<file>` | host; on a client, set to anything | Host traces go to the named file. Client diagnostics go to standard error and can include SSH proxy configuration. |
| `YONDA_HOME` | host and client | Where Yonda keeps its sockets, its calls and notices and what the open app says of itself, instead of `~/.yonda`. |
| `YONDA_DEBUG` | the app | Logs input events including key codes and pointer actions, and when pictures arrive. Keep this output private. |

`yonda strategies` lists the choices, parameters and defaults. By default the host
uses `steps` for pacing, `none` for QUIC transport and `ltr` for repair.
On the host, `yonda host pacing` shows the active choices. The commands
`yonda host pacing <strategy>`, `yonda host transport <strategy>` and
`yonda host repair <strategy>` apply to running and future streams until the host
restarts. A bitrate chosen in a viewer stays fixed. See
[streaming.md](streaming.md#how-much-is-sent) for how a switch starts a new record.

The build and test scripts describe their own variables.

## Where a change belongs

Ask in this order, and stop at the first yes.

1. **Would another platform have to make the same decision?** Then it is core. Write it
   so that it is told what it needs (a value, the time, an interface) and test it there,
   with no platform in the test.
2. **Is it something one system or one technology does?** Then it is an adapter, behind an
   interface of the core. If the core has no interface for it, the interface is the change
   to make first, and it is a core change.
3. **Is it how a person or a program asks for it?** Then it is a program: arguments,
   printing, bindings.

And the cases that come up:

- **A new platform** starts with a role and the interfaces it requires.
  Reuse working adapters and supply missing capabilities in the platform's
  own code. See [adding a platform](platforms.md#adding-a-platform).
- **A new way of pacing** is a `Pacer` in `yonda-host::pacing`, entered in the list there
  with its description and source. A new way of sending packets is a controller in
  `yonda-direct`, entered the same way. Neither changes anything outside its module.
- **A new thing Yonda does** starts with its row in the table of what carries what. Its
  messages go in `yonda-protocol`, its decisions in the core, and what carries it behind
  an interface.
- **A new setting** gets its meaning in the core (`settings.rs`) and is found by the
  platform.
- **A change to a seam or to a message** is a change for every adapter and for every
  version already installed. Every adapter is brought along in the same commit, the tables
  here are corrected in it, and an older host or client must keep working with a newer
  one: a message one side does not know is skipped, and a field added later is optional.
- **A module does one thing.** When a file is two things, it becomes two files before it
  grows further.
- **Words.** *Host* and *client* (the app calls them sharing and viewing). *Direct
  connection* for the QUIC one. *Strategy* for a choice of pacing, transport or repair;
  *algorithm* only for what a paper or a standard calls one. *Core*, *adapter* and
  *program* for the three rings.

## What is checked, and what is not

| Rule | Checked by |
|---|---|
| Core depends only on the protocol, `serde` and `serde_json`; host and client not on each other | `crates/rules` |
| Core avoids platform configuration and direct system access | `crates/rules` plus Windows and WebAssembly builds |
| A pacer is told the time | `crates/rules` |
| Every public trait of the core is a marked seam; the table of seams and the marks in the code are the same; what the table names is where it says | `crates/rules` |
| Adapters do not depend on programs; programs hold no platform code | `crates/rules` |
| Only the full app includes both kits and the sharing UI. The sharing UI can use the host kit without pulling in a viewer. Each standalone product includes its own kit. | [Native module checks](../Scripts/check-darwin.py) traverse SwiftPM dependencies, including indirect paths |
| Codecs stay independent of generated bindings and app utilities. | The same dependency check starts at `YondaVideo` and `YondaAudio` |
| Native libraries cannot depend on executables or tests. Local Swift imports must be reachable in the target graph. | SwiftPM and the compiler's import list in the [same checks](../Scripts/check-darwin.py) |
| Shared Swift modules may only reach other shared Swift modules and the generated bindings. | The [Darwin checks](../Scripts/check-darwin.py) follow indirect dependencies and compile the shared sources against installed iOS device and simulator SDKs. |
| Formatting, lints | `cargo fmt --check`, `cargo clippy -- -D warnings` |
| An older side works with a newer one | `Scripts/integration-test.sh` with `YONDA_REMOTE_BIN` |
| Both viewers follow the same connection, window, silence and picture rules | [Session tests](../platforms/darwin/Tests/YondaViewerTests/SessionTests.swift) and [picture tests](../platforms/darwin/Tests/YondaViewerTests/PictureTests.swift) exercise the Rust decisions through Swift bindings. |
| The viewer can reopen a picture and identify an unavailable remote helper. | [Session loopback](../platforms/darwin/Tests/YondaViewerTests/SessionLoopbackTests.swift) runs against the temporary SSH server in `make check-all`. |
| A strategy's description is true | nobody: by measuring |

[GitHub Actions](../.github/workflows/check.yml) runs `make check` and a separate Swift
build and test job on pull requests and pushes to `main`. The Swift job and
`make check-all` run the [native module checks](../CONTRIBUTING.md#native-module-checks)
after generating bindings. The Rust checks have no Swift dependency.
Run `make check-all` locally on macOS for the end-to-end test.
It rebuilds and replaces `build/Yonda.app`, which
disconnects viewers using that copy. The test shares a generated pattern. Real window
capture still needs a manual check with permission to record the screen.

## Current limits

- **Platforms.** Only macOS has been run. Linux still needs a port source and
  window support. Windows has no adapter. Its system SSH client needs testing
  for the connection sharing and port forwarding used by Yonda. A client
  without a usable SSH program would need an SSH implementation in an adapter.
- **Tests.** The Rust window channel tests use Unix socket pairs. The viewer
  state and picture policy tests require no transport or display.
- **Pacing.** The pacer uses client feedback. It does not see QUIC delay,
  packet loss or congestion window measurements. The [recorded comparisons](streaming.md#steps-and-gcc-on-the-same-path)
  used `bbr` for both pacers. The `cubic` and `bbr` measurements used different
  relays, so they cannot establish which transport performs better on the same path.
- **Evidence.** The [CLI probe](../crates/apps/yonda-cli/src/window_commands.rs)
  counts incoming frames without decoding them. `yonda report` fetches numeric
  events. The latest record can belong to any client, and a strategy change
  can split a stream across records. Neither command saves pictures.
  [Pacing replay](streaming.md#playing-one-back) holds feedback constant.
  Measuring how a different decision affects later frames requires a network
  model or another run on a comparable path.
- **Loss recovery.** Both `keyframe` and experimental `ltr` wait for client
  feedback. A new viewer needs a complete first keyframe. There is no
  retransmission of individual pieces. Spare pieces that make up for lost ones are sent
  only with a repair strategy chosen for it (`ltr:spare=0.5`).
- **Session state.** Restarting the host disconnects viewers, clears the
  in-memory stream records and discards runtime strategy changes. Viewers
  must reconnect manually.
- **Calls.** Pages are http ones, and calls are answered in the full app. The web view is WebKit: it has none of the browser's sign-ins, and a page may look
  different in another engine. macOS refuses notifications to an app without a developer's
  signature unless the app itself is in an Applications folder; a link there is not
  enough. The app then says why, and shows calls in its
  menu bar item and window.
- **Controls.** The app offers the size, frame rate and bitrate of the picture. Strategy
  selection, record export, stopping a server, closing a window of the host and port
  mirroring without the app use the CLI. So do files over 200 MB, or more than 100 of
  them. Folders cannot be copied.
  Agents can invoke the CLI directly. There is no MCP server.
