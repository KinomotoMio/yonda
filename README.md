# Yonda

**Point at what you mean. Your agent can point back.**

Your agent calls you over to the page it built. Try it, point at a photo
and say “Keep this one.” The agent gets your words, a picture and the exact
element you picked. It can mark a place on the live page for you, too.

[Answer a call](#let-an-agent-call-you) on the same Mac or from another one.
The **host** keeps your terminal, agent and dev servers running. From a second
Mac (the **client**), open a window, try a forwarded port on `localhost` or
drop a file into the project.

[Vision](docs/vision.md) · [Build and install](#install) · [Connect](#connect) · [CLI](#terminal-workflows) · [Contribute](CONTRIBUTING.md) · [License](#license)

## Install

On **Apple silicon with macOS 26 or later**, run this on each Mac and choose
a component. The prebuilt packages need neither Rust nor Xcode.

```bash
curl -fsSL https://yonda.dev/install | bash
```

**The v0.4.0 packages are ad hoc signed and have no Apple notarization
ticket.** macOS may block a download. You can [review the installer](https://yonda.dev/install),
[download the ZIPs](https://yonda.dev/releases) or build from source below.
The installer checks the archive against its embedded SHA-256 digest before
extracting it. It runs as your user and leaves macOS security settings alone.

| Option | What to run after installation |
|---|---|
| `--app` | Open `~/Applications/Yonda.app` to share and view windows. Includes the CLI. |
| `--host` | Run `~/.local/bin/YondaHost` to share from Terminal. Includes the CLI. |
| `--viewer` | Open `~/Applications/YondaViewer.app` to control another Mac. |
| `--cli` | Run `~/.local/bin/yonda version` for the command line only. |

For a first connection, choose the full app on both Macs and follow
[Connect](#connect). To skip the menu, pass a component flag.

```bash
curl -fsSL https://yonda.dev/install | bash -s -- --cli
export PATH="$HOME/.local/bin:$PATH"
yonda version
```

Repeat the same command to upgrade or append `--uninstall` to remove the
selected component and keep your settings. Quit the app or stop the host first.
The installer stops while an app is open, but does not notice a running host.
It also stops if you put a copy in `/Applications` or `~/Applications` yourself.
Move that copy to the Trash, or keep it and update it by hand.
To macOS every ad hoc signed version is a new app, so after an upgrade allow
Screen & System Audio Recording and Accessibility again on a Mac that shares.
The app, host and CLI share one command path. Uninstall the previous provider
before switching. The installer stops if it finds a conflicting file or link.
Check `type -a yonda` for older copies elsewhere on your PATH.

## Build from source

With the prerequisites below, append `--from-source` to a component flag to
build the same release locally. To work from a checkout instead, copy the
repository URL from **Code** on GitHub and replace `<repository-url>`.

```bash
git clone --depth 1 --branch v0.4.0 <repository-url> yonda
cd yonda
```

### Terminal only

For port mirroring and file transfer, install a current stable Rust toolchain
and the Xcode Command Line Tools. The CLI uses Cargo and the system linker.
You can skip the full Xcode and Swift build.

```bash
make cli
export PATH="$PWD/build:$PATH"
yonda version
```

This adds the CLI to the current shell. File drop only needs the CLI on the
client. For port mirroring, also run `make cli` on the host and make the command
available to noninteractive SSH sessions. If you have no existing installation,
run these commands on the host from the repository root.

```bash
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/build/yonda" "$HOME/.local/bin/yonda"
```

Keep the checkout in place while using the symlink. Complete the first two
steps in [Connect](#connect), then go to [Terminal workflows](#terminal-workflows).

### Share and view windows

Install stable Rust and full Xcode with Swift 6.2 and the macOS 26 SDK or
later. Make sure `xcodebuild -version` reports the Xcode installation you
intend to use. For a first connection, build the full app on both Macs.

```bash
make app
open build
```

In Finder, move `Yonda.app` to `/Applications` or `~/Applications` and
open it from there. The host's SSH session looks for the bundled helper in
these locations. You can skip the separate CLI installation on both Macs.

| Build target | Output | Use it for |
|---|---|---|
| `make app` | `build/Yonda.app` | Sharing and viewing, including the CLI |
| `make viewer` | `build/YondaViewer.app` | Viewing and controlling another Mac |
| `make host` | `build/YondaHost/` | [Sharing from Terminal](#standalone-host) with the included SSH helper |
| `make cli` | `build/yonda` | Port mirroring, file transfer and diagnostics |

Local builds use ad hoc signatures by default. After rebuilding, macOS may ask
you to grant permissions again. If you have a development certificate, you can
[select it explicitly](docs/distribution.md#local-signing) for repeated builds.

## Connect

1. **Enable SSH on the host.** In **System Settings → General → Sharing**, turn on
   **Remote Login** for the account that will run Yonda. Only allow trusted users.
2. **Check SSH from the client.** Replace `<host>` with your SSH destination
   throughout this guide. Run `ssh <host>`, verify the host key, then sign out.
   Check that `ssh -o BatchMode=yes <host> true` succeeds without a prompt.
   The viewer has no terminal for SSH questions.
3. **Open a running page.** Open Yonda or YondaViewer on the client, enter the same
   SSH destination under **Connect to Another Mac** and press Return. The window shows the
   host's dev servers as they look, each with its project and, in a worktree, its branch,
   and the full app shows those of this Mac too. A click opens the
   page, running, in all of the window. Rest the pointer at the window's upper edge for
   the way back, **Reload** and **Open in Browser**, which takes it to where you are signed
   in. A file that the page exports is saved in this Mac's Downloads folder, and the page stays.
   A page may use this Mac's microphone when you allow it, and stops recording when you leave it.
   Minimizing the window or hiding Yonda does not stop it.
   **Open in New Window** under **⋯**, or a click with **Command**, gives a page a window of its
   own, as it is, so that you can have several beside each other.
   If its port is in use on this Mac, Yonda picks another one. The host
   needs the `yonda` command for this, and neither sharing nor any permission.
   **⋯** on a page, or a click with the other mouse button, has what else can be done with it.
   **Stop…** ends the dev server together with whatever would start it again. Yonda asks first,
   says what came of it, and leaves a server running that has an agent at work inside.
   To show a page, Yonda loads it once out of sight, signed in to nothing, and again
   when you come back to the window after a while.
4. **Share the host's windows**, if you want those too. On the host, in
   **Yonda → Settings → Sharing**, enable **Share this
   Mac’s windows**. Grant **Screen & System Audio Recording** to capture windows
   and **Accessibility** to control them, which closing a window there from here
   (`yonda close`) needs too. Quit and reopen Yonda after granting
   screen recording permission.
5. **View a window.** On the client, click **Try Again** below the host's pages, or connect
   again, and choose a window or display there. **⋯** closes a window there or quits its
   application. Quitting asks first, and closing does where an agent is at work in the
   application. An application may ask about work that is not saved, which you then answer in
   its window. Finder, Yonda and network tools with a system extension are not quit from here.

**Who can control the host?** Anyone able to run commands as the sharing account
can connect to the service while sharing is on. There is no separate approval
prompt for each viewer. Closing the host window leaves sharing active in the menu
bar. Yonda remembers that setting on launch, and keeps the Mac from going to sleep by
itself while it shares, which you can switch off there. Closing the lid still does. To disconnect viewers and
keep sharing off, disable **Share this Mac’s windows**. Remote Login and port
forwarding have separate controls.

### Working with a host window

- Opening a window brings it to the front on the host. A display shows its current
  Space. Input uses the host's real pointer and keyboard focus, so it can interrupt
  someone working at that Mac.
- With the picture focused, keyboard shortcuts go to the host. **Command-Q**
  stays local. Input methods work here: compose Chinese as in any other app, and
  the host gets the finished characters. While you do, the host's own input method
  is set aside. The bar for sending a longer text at once is in the toolbar.
- Hover over the toolbar info icon for round-trip delay, bitrate, resolution and
  frame rate. Click to keep the readout open. The picture's size, frame rate and
  bitrate are chosen beside it, or in **Settings → Viewing**. Left alone they suit
  the connection. A bitrate you choose is held, and can cause stalls on a slower
  link.
- Two windows of the host can be open at once, displays included. **Open in New Window**
  under **⋯**, or a click with **Command**, gives one a window of its own here, and a small window
  mark in the list says that it has one. Closing that window ends the view only. After the
  connection was lost, each comes back by itself unless its window has closed there meanwhile. Two
  windows of one application are heard once, and beside a display nothing else is. With
  automatic bitrate, the last visible window you used has priority. The other picture
  updates less often to leave room for it. Both Macs need this feature. On a slow link
  covering or minimizing the other window stops its picture altogether. Whether an application goes on
  drawing while another window covers it on the host is up to that application, and has not been
  checked.
- Resizing a window on the host
  keeps the original stream dimensions. Pointer shape is unavailable.
- When the host has locked its screen, Yonda says so. Its windows can be used again once
  it is unlocked. Its pages work either way.
- You hear what plays there. A window brings the sound of its whole application, a
  display that of its Mac, notifications included. Switch it off with the speaker in the
  toolbar, and nothing is sent; Yonda remembers that. The host's own speakers stay as they
  are, so with both Macs in one room you hear everything twice. A browser or the iOS
  Simulator may play through a helper process that a single window leaves out: open the
  display instead. Changing the picture's size or settings interrupts the sound briefly.
  Without a speaker in the toolbar, the host runs a version of Yonda that sends no sound.
- Copy in the host's window and paste here, or the other way round, text or a picture.
  What you copied here is sent only when you paste into the host's window. Switch this
  off in **Settings → Viewing**.
- Drop files on the host's window, or copy them in Finder and paste them there: they are
  copied to the host and pasted where its cursor is, not where you let go of them. If you go
  on typing meanwhile, press **Command-V** when Yonda says that they are there. This takes
  up to 100 files and 200 MB at a time, no folders. They stay in `~/.yonda/drops` on the host until
  you delete them. A host with version 0.2.0 or older pastes their paths.
- The start page lets some of the desktop through. If that makes it hard to read over a
  dark one, turn off **Translucent background** in **Settings → Viewing**.

### Standalone host

For an installer-managed host, run `~/.local/bin/YondaHost` in place of step 4.
For a host built from a checkout, run `make host` on the sharing Mac and use the following
steps in place of step 4 above. The SSH session needs the included `yonda`
helper. If you do not already have one installed, run these commands from the
repository root.

```bash
mkdir -p "$HOME/.local/bin"
ln -s "$PWD/build/YondaHost/yonda" "$HOME/.local/bin/yonda"
./build/YondaHost/YondaHost
```

The symlink points to this checkout. If a helper already exists, check its
version and location before changing it. To start sharing with the existing
helper, run `./build/YondaHost/YondaHost` directly.
Run the host in the logged-in desktop session. Follow its permission messages,
restart it after granting access, and leave it running. Press **Control-C** to
stop. Run only one sharing service per account.

## Let an agent call you

An agent that needs you can call you, on this Mac or from the one this Mac is connected to:
for a decision, for something only you know or can do, or to try what it made. Set it up once, by telling your agent:

> Run `yonda hook --help` and add Yonda's hook to your settings.

From then on Claude Code or Codex knows it can call you. While you are with it, it tells you in
the conversation, as ever. When it is about to stop while you are connected to its Mac from
another device with Yonda, it is reminded to call you if there is something only you can settle.
Sharing a window or the whole display still allows this reminder. In **Settings → Notifications**
on the Mac running the agent, choose **Always** to get that behavior on a single Mac, or
**Never** to skip the reminder. An agent can still make a call you ask for.

**Follow me** sends alerts to the available Mac you most recently used to control this one,
then to the most recently active viewer. They come here when no viewer is available. You can
pick a specific connected Mac, this Mac, or all devices instead. Use matching versions of the
full app and host command for single-device alerts. Older versions may notify independently.

Beside calls, you are notified when an agent stops, with its last words, when Claude Code asks
you something with options, and when either waits for a permission: on this Mac and from the
one it is connected to, also with Yonda's windows closed. It only tells. A click leads to the
window the agent runs in, where you answer. You hear nothing of an agent whose window you are
in. In Notifications, turn status alerts for stops and waits on or off separately. Open
**Muted projects** to find a project or restore its alerts. These choices apply on this
device and leave direct calls alone. If you set the hook up before, run
`yonda hook --help` again for the entries that tell of questions and permissions.

You can answer hours later. Claude Code goes on by itself then. Codex would have stopped
listening, so the hook waits for you there, and the conversation shows as busy until you
answer. Interrupt it to go on in the conversation instead.

Without the hook, ask for a call in a prompt:

> When you need me and I am not here, run `yonda call --help`, then call me and wait.

You get a notification with the agent's question, and can answer in it: pick one of the
answers offered, write your own, or say that it is done. **Not Now** keeps the call and
reminds you later. A click opens a small window with the background.

A call can also bring a running page. Use the page, click **Point** to pick the part you mean,
and answer. The agent receives your words, a selector for what you pointed at, and a picture.
When it asks about the page again in the same conversation, the question changes in the same
window. Different agent sessions can ask about the same page in separate windows.

The agent can point too. The page then scrolls to what it means, with a line around it and what
the agent says beside it. Of several places you go from one to the next and answer each; the
agent gets one answer, when you send it. Versions of a page open together: switch between them
where you are in the page, and choose one.

**In a native Mac app**, you can point at a detail in a window and the agent
can point back on the same picture. For calls between Macs, upgrade both
to v0.4.0 or later. Earlier versions can open the app but cannot exchange
pictures.

The agent need only name the app in the call, for example
`yonda call "Where should the drums come in?" --window "Logic Pro"`.
Open the app from the call and stop where you mean. In the full Mac app, choose **Point in
Window** in the call or in the toolbar of the remote window. If several windows or questions
match, pick one. Click the still picture to point or drag a box around a part of it. You can
add a note, clear the mark or cancel. The app in the picture receives none of those clicks.

Only sending shares the whole pictured window, including its title bar. The agent gets the
marked PNG on the machine where it called, your words and the position in pixels from the
top left. On this Mac, taking the picture needs Screen Recording permission. For a window
of the other Mac, Yonda uses the picture already on screen. It never substitutes a display.

The agent can point back. If your picture came from call 14, it can ask
`yonda call "A beat earlier, here?" --on 14 --at 860,320`. You see the very same frame,
even if you have moved the playhead or closed Logic Pro. The agent's mark is blue.
Reply in words or point somewhere else. Only the reply and any new coordinates go back.
For a box, use `--at x,y,width,height` in pixels from the top left. The picture belongs
to the original conversation and is available for a week from the first call.

- The agent needs `yonda` on its `PATH`. See [Terminal workflows](#terminal-workflows).
- If no call reaches you, tell the agent to run `yonda doctor`.
- Codex runs commands in a sandbox that may neither write to `~/.yonda` nor open an app.
  Add the full path of that directory to `writable_roots` under
  `[sandbox_workspace_write]` in Codex's `config.toml`, and leave Yonda open.
- Keep Yonda itself in `/Applications` or `~/Applications`. macOS refuses notifications to
  this build anywhere else. If the installer put it in `~/Applications`, leave it there:
  the `yonda` command leads to it. Calls also appear in the menu bar and first in the window.
- Closing Yonda's windows leaves it in the menu bar, so that you can be called.
- To be called from another Mac, connect to it once. Yonda stays connected with its windows
  closed, connects again after the network was away, and does so when you next open it.
  The page opens here, and your answer goes to the agent there. **Disconnect** ends that.
- The page a call brings is an http page.
- An agent never needs a password, a key or a code by way of a call. Do not give it one.
- The app speaks English and simplified Chinese, whichever this Mac does.
- No answer is never taken for a yes. An answer is also no proof of who gave it, so do not
  use it to authorize something that needs one.

## Terminal workflows

If you followed [Terminal only](#terminal-only), skip this setup. If you
installed the full app in `/Applications`, add its bundled CLI to this shell.

```bash
export PATH="/Applications/Yonda.app/Contents/Helpers:$PATH"
yonda version
```

Replace the placeholders before running these commands.

| Command | Effect |
|---|---|
| `yonda call "<what it needs>" --task "<words>"` | Reach the person and wait for the answer. `--page` brings a page to try. `--window` names an app whose window they can point in. `--on` points back on their picture. `yonda call --help` has the rest. |
| `yonda calls` | List the calls of the last week. Add a number to read one and its answer. |
| `yonda hook` | For an agent's own hooks: tells it of calls, reminds it according to your notification settings, and notes for you that it stopped or waits. `yonda hook --help` says how to add it. |
| `yonda doctor [<host>]` | Say what does not work on this Mac, or on the way to the host and there, and what to do about it. For programs there are `--json` and an [exit status](docs/platforms.md#installation-and-diagnostics). |
| `yonda up <host>` | Mirror project ports on the client. Keep it running to follow new servers and reconnect after interruptions. Press Control-C to stop. |
| `yonda stop <host> <port>` | Stop the dev server on a port of the host, with whatever would start it again, and say what came of it. One with an agent at work inside is left running. `--force` ends a server that does not stop. |
| `yonda drop <host> <file>` | Copy a file into `~/.yonda/drops` on the host and put the remote path on the client clipboard. Add `--no-copy` to print it only. |
| `yonda windows <host>` | List windows and displays available to the viewer. |
| `yonda window <host> <id>` | Check that frames arrive for a selected window. |
| `yonda report <host>` | Save a JSONL performance record of the latest stream on the host. |
| `yonda replay <file>` | Summarize a record locally. Add `--pacing steps` to replay pacing decisions. |

The app mirrors by itself while it is connected. `yonda up` does the same without it,
and needs the CLI on both Macs, as `yonda stop` does. File drop requires only SSH and a shell
on the host. Run `yonda help` for all commands.

### Which ports are mirrored

On the host, run `yonda host ports` to preview the default selection. Yonda
looks for listeners whose working directory is below your home directory,
excluding `~/Library` and hidden directories. A linked git worktree counts
wherever it is, since coding agents keep theirs in hidden directories, and is
listed with its branch: `shop · new-sidebar`. Yonda skips SSH listeners and
ports in the ephemeral range. The client uses the same port number by default.
Use `--offset <n>` for conflicts. Review `yonda host ports --all` before using
`yonda up <host> --all`, which includes services outside the project filter.

### Connections and troubleshooting

SSH handles authentication, port forwarding, files and session setup. The host
offers a direct QUIC connection over UDP for video, input and feedback. The
certificate and token travel over SSH. If UDP is blocked or SSH uses a jump
host or proxy command, the session stays on SSH. Set `YONDA_DIRECT=off` in
either process's environment to keep all traffic on SSH.

Begin with `yonda doctor` on the Mac where something does not work, while Yonda is open
there. It says what is wrong and what to do about it, and changes nothing. If it is an agent
that cannot call you, have the agent run it: it may have another `PATH`, or a sandbox.
When one Mac cannot connect to the other, run `yonda doctor <host>` on the one you sit at.
It tries the way there as the app does, and hands on what the other Mac says of itself.

| Symptom | What to check |
|---|---|
| The viewer cannot connect | It says what is in the way and offers the next step: **Try Again**, or **Show How** with a command for Terminal. **Details** has what `ssh` said. A Mac that you connected to before is tried again by itself until it answers. For more, run `yonda doctor <host>`, or repeat the noninteractive SSH check in [Connect](#connect). Use the same host account that started sharing. |
| The helper is missing or outdated | SSH checks the remote `PATH`, `~/.local/bin`, `/opt/homebrew/bin` and `/usr/local/bin` before the helpers in `/Applications/Yonda.app` and `~/Applications/Yonda.app`. An older standalone CLI can take precedence. |
| No picture or input | The viewer says which of the two permissions is missing on the host. Allow it there and reopen the sharing app. |
| Video stalls | Try automatic viewing settings. Review a [stream record](docs/streaming.md#the-record) before attaching it to an issue. |

Records omit screen contents and window titles. **Keep raw logs private.**
`YONDA_DEBUG` can log key codes and pointer actions. Client `YONDA_TRACE`
output can include SSH proxy configuration.

## Development

Run `make check` for formatting, lints, Rust tests and the installed cross
targets. On macOS, `make check-all` also builds the app, checks native module
boundaries, runs Swift tests and checks streaming over loopback SSH.
**Both `make app` and `make check-all`
replace `build/Yonda.app`**, disconnecting viewers that use that copy.

- [Contributing](CONTRIBUTING.md) covers development and testing.
- [Architecture](docs/architecture.md) explains the current interfaces and data flow.
- [Applications across platforms](docs/platforms.md) maps products to modules and explains how to add a port.
- [Streaming](docs/streaming.md) describes the default `steps`, `none` and `ltr`
  strategies, runtime controls, measurements and replay limits.
- [Release guide](docs/distribution.md) covers source tags and optional local packaging.

## License

Yonda is available under either the [MIT License](LICENSE-MIT) or the
[Apache License 2.0](LICENSE-APACHE), at your choice. Third-party components
retain their own licenses. See [dependency notices](docs/distribution.md#license-files)
if you package your own build.
