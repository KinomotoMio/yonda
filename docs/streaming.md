# How a window's video gets across

What carries the video, how much of it is sent, how to choose otherwise, and how to find
out why a stream behaves as it does. Where this sits among the other parts is in
[architecture.md](architecture.md).

## The direct connection

A byte stream is the wrong thing to carry video: it delivers in order, so one lost packet
holds up every picture behind it, and the picture freezes and then plays out late. So when a
client opens a window channel, the host offers a second connection beside the SSH one: QUIC
over UDP, on a port the host picks (`crates/adapters/yonda-direct`).

- **The offer goes over SSH** and holds the port, the certificate the host will present
  there, and a token. The client trusts that certificate and no other, and the host serves
  only whoever brings the token. SSH has vouched for both ends, so no key or name is set up
  for this.
- **The client tries the address `ssh` connects to** (what `ssh -G` resolves). A jump host
  or a `ProxyCommand` leads somewhere a datagram cannot follow, and a firewall may drop UDP:
  then everything stays inside SSH.
- **The offer stands for the whole session.** While the client has no direct connection it
  tries again, every 2 seconds at first and every 30 at most, so it gets one when a network
  comes up, and gets another when the network changes under it. A newer connection replaces
  an older one.
- **Video goes in datagrams**, which are not sent again when lost. **Input, the client's
  reports and its requests for repair go on a stream** of the same connection, which
  does deliver everything, and does not queue behind video.
- **When the direct connection is lost** (5 seconds of silence), video returns to the SSH
  connection in the middle of the stream.

`YONDA_DIRECT=off` on either side keeps everything inside SSH. Either side older than this
does the same without being asked.

### Frames in datagrams

A frame is cut into pieces that each fit one datagram (`yonda-protocol::datagram`). Each
piece starts with an 18-byte header carrying the sequence number, timestamp, keyframe
and repair flags, stream number, piece index and piece count.

The client discards incomplete frames and frames that depend on them. It reports
missing pieces and requests repair at most once every 300 ms while frames are missing.
It can resume on a keyframe or a frame marked as repairing the loss. If the decoder
itself fails, the viewer explicitly requests a keyframe.

A frame may be followed by **spare** pieces (`yonda-protocol::spare`), if the repair
strategy is chosen with `spare` above 0. Any spare stands in for any piece that was lost, so
a frame of twenty pieces and three spares is whole once any twenty of the twenty-three
arrived, with no round trip. How many are sent follows what the transport counts as lost:
none on a path that loses nothing. They are paid for out of the encoder's rate. Their
index counts on from the pieces, which a client from before spares ignores.

Datagrams do not keep their place among the messages that say which window is open, so each
carries the number of its stream, and the client holds frames of a stream it has not been
told about yet.

### Sound

Sound is Opus, 48 kHz in two channels, in packets of 20 ms (`yonda-protocol::sound`). They
are numbered by when they were captured, so what follows a silence says where it belongs. A
packet goes in a datagram of its own, which has no pieces and takes no number among the
frames; a client from before sound passes it over, and is never sent any, since it does
not ask. It is never sent again. Where the transport counted more than one packet in two
hundred lost over the last 30 seconds, each datagram carries the packet before it as well,
and a single loss is not heard. Inside SSH a packet goes ahead of the pictures that have
yet to be written, and of what cannot leave only the last ten are kept.

After 0.4 seconds of silence nothing is sent until something sounds again.

**Its bits come out of the pictures'.** What sound took in the last second, with 60 bytes a
packet for headers, is taken off what the pacer allows before the encoder of the pictures
is told, up to a quarter of it. At 96 kbit/s that is about 120 kbit/s. Sound is encoded at
96 kbit/s where the pacer allows 2 Mbit/s or more, at 48 from 600 kbit/s and at 24 below.
The pacer is told nothing of sound: it goes by pictures alone, and a record played back
decides the same with it as without. While the pacer has the stream stopped there is no
sound either.

The client plays a packet as soon as it can without running dry
(`yonda-protocol::playout`): as long after the quickest as the latest of the last 500 took
longer, up to 100 ms, and 10 ms more. A packet that does not come is made up for, up to five
in a row. The speed is off by half a percent at most, which keeps the two clocks together.
On macOS the [player](../platforms/darwin/Sources/macOS/YondaViewerKit/SoundPlayer.swift)
keeps 30 ms decoded ahead of the output device. A device takes several hundred frames at
once, so the player goes by how far it must have got since: asked for unevenly, packets
would seem late that are not. Nor does it catch up in a burst after a hold-up, which would
ask for what has yet to come. The device is open while something sounds and for five
seconds after.
In tests, on made-up paths told the time:

| Path | Made up | Played after it was sent, middle |
|---|---|---|
| 20 ms, uneven by about 1 ms, clocks up to 100 millionths apart | 0% | 37 ms |
| 20 ms, uneven by about 5 ms, one packet in a hundred up to 80 ms late | 0.1% | 106 ms |
| 20 ms, uneven by about 8 ms, 2% lost | 1.9% | 87 ms |
| the same, each packet sent twice | under 0.1% | 107 ms |

None of this has been heard on a real connection.

## How much is sent

The host chooses a **strategy** for each of three decisions.

- **Pacing** (`yonda-host::pacing`) sets the encoder's bitrate and frame rate and
  decides when to pause sending. The default is `steps`.
- **Transport** (`yonda-direct`) controls when QUIC packets may leave. The default
  is `none`, which leaves that to the pacing. Video inside SSH bypasses this layer.
- **Repair** (`yonda-host::repair`) decides how to resume after a loss, and how much is
  sent to avoid having to. The default is `ltr`, with up to half
  a frame in spares where the path loses any.

List the strategies, their sources, known limitations and parameters with

```bash
yonda strategies
```

There are three for the transport: `cubic` and `bbr`, which are the connection library's,
and `none`, which holds nothing back and leaves how much is sent to the pacing strategy
alone. `gcc` over `none` is Google Congestion Control as it was designed to run, with no
second controller under it.

A keyframe is self-contained. `ltr` instead sends a smaller frame
based on a long-term reference the client reported handing to its decoder. It falls
back to keyframes when the client or encoder lacks support. Selecting `ltr` before
opening a window lets the encoder keep references from the start. Enabling it for the
first time mid-stream requires a new keyframe, which can itself be lost. Both strategies
wait for feedback. Neither resends missing pieces. See the
[measurements on a lossy relay](#steps-and-gcc-on-the-same-path).

`yonda strategies --json` gives the same list to programs. To override the defaults,
set one or more variables in the host's environment before starting it. For example,

```text
YONDA_PACING=steps:start=1000000
YONDA_TRANSPORT=bbr
YONDA_REPAIR=ltr
```

All three can also be chosen while the host runs, on the host:

```bash
yonda host pacing                    # what the host uses for each of the three
yonda host pacing gcc:probing=1      # pace by this from now on
yonda host transport none            # carry direct connections with this from now on
yonda host repair ltr:spare=0.5      # answer a loss with this from now on
```

A stream being sent begins afresh: with the pacer chosen, from where that pacer starts,
and with a record of its own from there that says what it is paced by, carried with and
what a loss in it is answered with.
`yonda host report` is then the new combination's stretch and `yonda host report --back
1` the one before it. A connection that is running goes on with the new transport from
its next packet, where a new connection would start: the connection library has no way
to exchange a controller, but each one here stands behind one of ours, which keeps the
record of the path and can put another in its place. That is the way to set two strategies
beside each other: the same path and the same person at work, a few minutes of each, and
more than one turn of each, because a path changes by the minute. A stream whose rate the
person watching chose (*Custom*) keeps it. The host keeps the records of the
streams that run and of the last three before them, so save a stretch before choosing for the
fourth time after it. The choice lasts
until the host is started again.

A pacer can also ask for a probe: a few datagrams that carry nothing, sent faster than the
video is, of which the client says when each arrived. How fast they arrive, set against
how fast they were sent, says whether the path carries that rate without the video having
to be sent at it first. Probes go where datagrams go, on the direct connection only, and a
client from before them passes them over and says nothing.

What a pacer is told: whether there is a direct connection; a frame was handed to the
connection; the client says it arrived whole, and when by the client's clock; the client
says it will not arrive whole, and how much of it did; the client says it was shown; a
frame was left out; a probe's datagram was sent, or arrived; and time passing. What
it says: the rate to aim for, whether to stop or resume, and probes to send. A pacer uses of this what its
method needs: `steps` goes by when frames were shown and when they were left out; `gcc` by
when they arrived and how much of each did. In the app, *Custom* under *Viewing* is the
`fixed` strategy with what was chosen there.

Two pacers adapt. `steps` was made by hand for this project. `gcc` is Google Congestion
Control, written from its draft (`draft-ietf-rmcat-gcc-02`) and, where the draft gives no
value or differs from what is deployed, from libwebrtc; every such place is listed at the
top of `crates/core/yonda-host/src/pacing/gcc.rs`. It is here to be compared, not because
of where it comes from. A record made before the client said when frames arrived tells it
nothing, so playing such a record back to it shows a rate that never moves.

By itself `gcc` is the estimator of the draft, and on a screen that is still most of the
time that is not enough ([below](#steps-and-gcc-on-the-same-path)). `gcc:probing=1` adds
what WebRTC runs beside it (`crates/core/yonda-host/src/pacing/probing.rs`, from
libwebrtc): it notices when less is being sent than may be, and probes: when a stream
starts, at 3 and 6 times where it starts; every five seconds while less is sent than may
be, at twice what it aims for, each result that comes close followed by a probe at twice
that; and for most of what it had, after a large fall. A probe is fifteen milliseconds at
its rate, a few kilobytes. The two [brief relay trials](#steps-and-gcc-on-the-same-path)
with probing lasted 15 and 20 seconds, too little to rank it against other strategies.

### Adding one

A pacer implements `Pacer` (`crates/core/yonda-host/src/pacing/mod.rs`), is entered in
`strategies()` beside it, and is made in `pacer()`. A transport strategy is a congestion
controller of the connection library, entered in `strategies()` in
`crates/adapters/yonda-direct/src/lib.rs` and made in `control()`. Repair choices are listed in
`crates/core/yonda-host/src/repair.rs` and applied in `share/mod.rs`.

The entry is part of the work. It names a source that can be looked up (a standard, a
paper, an implementation), or says plainly that there is none. It says what the strategy
has been seen to do badly, with numbers and the kind of path. And every number someone
might reasonably change is a parameter with a default and limits, not a constant.

A pacer is told the time instead of asking for it, so it can be run against a simulated
link in a test (see the tests of `pacing/controller.rs`), and against a recorded stream
with `yonda replay` (below).

## Finding out why a stream behaves as it does

The host records stream events automatically. When a window stalls, fetch
the record while the stream is still open or shortly after closing it.

### The record

The host keeps the records of the streams that run, of which there is one for
each open window, and of the last three that ended, in memory. Each holds up to
100,000 events, so the time covered depends on the event rate. A strategy
change starts a new record. Restarting the host clears all records.

Run this command on the client, replacing `<host>` with the SSH destination.

```bash
yonda report <host>
```

The command retrieves the most recent record across all clients. It writes
`yonda-record-<date>-<time>.jsonl` and prints a summary in ten-second intervals.
Use `--back 1`, `--back 2` and so on to select an earlier record. On the host itself,
`yonda host report` retrieves records without SSH.

Records omit screen contents, window titles, host names and network addresses.
Review the JSONL file before sharing it. Keep raw trace and debug logs private.

The [record format](../crates/core/yonda-protocol/src/record.rs) uses one JSON
object per line. The header contains the format and Yonda versions, pacing
strategy, optional transport and repair settings, picture dimensions and maximum
frame rate. Subsequent lines describe events in microseconds from the start
of the stream.

| Line | What happened |
|---|---|
| `sent` | A frame was handed to the connection: its timestamp and its bytes. |
| `shown` | The client acknowledged the frame. The [macOS viewer](architecture.md#a-window-from-one-machine-to-the-other) sends this after a decode attempt, even if decoding failed. Actual display is unknown. |
| `left_out` | A frame was left out, because the connection had not taken the ones before. |
| `arrived` | The client said the frame with this timestamp arrived whole, and when by its own clock, which starts anywhere. |
| `incomplete` | The client said a frame sent in datagrams will not arrive whole: how many of its pieces did. Nothing of it, when both numbers are 0. |
| `gaps` | Which pieces of that frame did not arrive: each run of them as the first and how many. A frame's pieces are sent one after the other, so a run is datagrams lost in a row. |
| `probe_sent` | A datagram of a probe was handed to the connection: which probe, which of its datagrams, its bytes. |
| `probe_arrived` | The client said that datagram arrived, and when by its own clock. |
| `turn` | The pacer was asked whether to stop or go on, as it is several times a second. |
| `probe` | The pacer asked for a probe: datagrams that carry nothing, so many bytes in so many of them at such a rate, to find out whether the path carries that. |
| `rate` | What the pacer aims for from here on, in bits and frames a second. |
| `background` | The viewer's ceiling in bits per second after pacing. Zero clears it. Replay preserves the ceiling alongside the pacer's own decisions. |
| `stopped`, `resumed` | The pacer stopped the stream, or started it again. |
| `keyframe` | The frame with this timestamp was a keyframe. |
| `mend` | The frame with this timestamp mends: built only on frames the client said it decoded, and sent because the client could not use what came before. |
| `keyframe_asked` | The client asked for a keyframe: it could not use a frame. |
| `direct` | Video went over to the direct connection, or back. |
| `sound` | Sound was sent since the last such line, once a second at most: how many packets of 20 ms, their bytes with headers, and how many went with the packet before again. No pacer is told. |
| `path` | A twentieth of a second of the direct connection's path: bytes sent, acknowledged and lost, the quickest and slowest acknowledgement, the window and what was in flight. |

While the client says nobody can see the picture nothing is sent, so a record shows no
frames for that time, only `turn`s, as it does while a screen does not change.

`path` counts as lost what the transport gave up on. On a path that delivers packets out
of order that is more than did not arrive: between two phone hotspots the transport gave
up on 2.8% of 52 MB while every one of 1811 frames arrived whole. What did not arrive is
what `incomplete` and `keyframe_asked` say.

The first six are everything a pacer is told, the next three everything it says. The
version in the first line is 1; it goes up when a line changes its meaning, not when a
kind of line is added, and a reader passes over lines it does not know. The path's lines
come from `yonda-direct::observe`, which notes every packet where the connection's own
congestion controller is told of it, at a few nanoseconds a packet.

### What a record comes to

The summaries from `report` and `replay` estimate how long the picture was broken.
An interval starts when a frame is reported incomplete, a frame is left out or the
client asks for recovery. It ends when the host hears that a frame at or beyond the
timestamp of the next keyframe or repair frame was shown. An open interval counts
through the end of the record. This measures feedback from the client, not what a
person actually saw.

The summaries include the number and duration of stills, runs of missing pieces,
time paused, delay from sending to hearing a frame was shown, and frames per second.
They distinguish frames acknowledged from frames that could produce a picture.
They also give the number and byte share of keyframes and repair frames, the bitrate
sent and the pacer's target at the fifth and fiftieth percentiles.

Compare strategies on the same path with similar screen activity. A still
screen generates few frames, and network conditions can change between runs.
Consider stall duration alongside bitrate and frame rate. There is no agreed
weighting for these metrics.

### Playing one back

```bash
yonda replay <file>
yonda replay <file> --pacing steps:start=500000
```

The first sums the record up as `report` did. The second tells the pacer named everything
the stream's own pacer was told, at the same moments, and sets what it aimed for beside
what was aimed for, with the first decision at which the two differ. `--output` saves what
it decided, as a record. It needs no host and no connection.

Played back to the strategy that made it, a record gives the decisions that are in it.
That is what makes the tool worth believing, and it is checked, in a test and end to end.

Replay feeds the same observations to both pacers. Once their decisions
diverge, a live run would send different frames and receive different feedback.
Use replay to locate that first difference. A test on a comparable network is
needed to measure the effect on the rest of the session.

### The trace

Keep trace and debug output private. On a client, `YONDA_TRACE` can print
SSH jump host or proxy details. In the viewer, `YONDA_DEBUG` can print
key codes, modifiers and pointer events. Use the reviewed JSONL record from
`yonda report` when sharing performance data.

`YONDA_TRACE=<file>` in the environment of the host program writes, for a person to read,
a line a second with the delay measured and what is being sent, a line each time a pacer
changes the rate with its reason, and the path as `link:` lines. It says why a pacer
decided, which a record does not.

```bash
open --env YONDA_TRACE=$HOME/.yonda/pacing-trace.log build/Yonda.app
```

A change to how a stream is paced is to be judged on a record from a real connection,
before and after. Tuning on a live session by eye is how `steps` came to have rules that
fire on top of each other.

## What has been measured

Between two Macs, December 2026. Few runs, one pair of machines:
enough to show where the trouble is, not enough to rank anything.

| Path | Video carried by | Strategies | What happened |
|---|---|---|---|
| Same local network, 12 ms there and back | SSH | `steps` | 30 frames a second at 10.7 Mbit/s. |
| Phone hotspot, through a relay that carries TCP only | SSH | `steps` | 0.1 to 0.3 Mbit/s, with stalls. |
| Phone hotspot, a relay 280 ms there and back, about 1.6% of packets lost | direct | `steps`, `cubic` | 0.1 Mbit/s, 2 frames a second. The transport's window fell to 10 kB and stayed. |
| Phone hotspot, a UDP relay 265 ms there and back, 2.1% lost | direct | `steps`, `bbr` | 7 Mbit/s at 28 frames a second, 318 ms mean delay. Then one hold-up of about a second took `steps` from 10.7 to 0.64 Mbit/s in 3.3 seconds. |
| Two phone hotspots of different carriers, direct, 34 ms there and back | direct | `steps`, `bbr` | 30 frames a second at 5 to 10 Mbit/s, shown 62 ms after sending, for a minute: no frame incomplete, no keyframe asked for. The transport counted 2.8% of bytes lost all the same, and its window fell under 60 kB ten times. |
| A UDP relay 271 ms there and back, the transport counting 2.7% lost | direct | `steps`, `bbr` | 69 keyframes asked for in 81 seconds, each costing a round trip with nothing to show. Later the transport's window fell from 72 MB to 290 kB with the path unchanged; 59 frames were left out in four seconds, and `steps` went from 10.7 to 0.25 Mbit/s and stayed there for minutes. |

The third and fourth were over different relays, so they do not compare `cubic` with `bbr`.
The last two are from records (`yonda report`), the ones before from traces.

### `steps` and `gcc` on the same path

One evening, one person at work on a screen that is still most of the time, the host told
to pace by one and then the other (`yonda host pacing`), three minutes each, twice over,
`bbr` under both. From the records' own measures; *held back* is the seconds in which more
than 200 kbit/s was sent and that was four fifths or more of what the pacer aimed for, of
the seconds in which that much was sent.

| Path | Strategy | Picture broken | Heard shown, middle / nineteen in twenty | Aim under 1 Mbit/s | Held back |
|---|---|---|---|---|---|
| Direct, 8 ms there and back, nothing lost | `steps` | 0.1%, 0% | 16 / 23 ms, 16 / 30 ms | 0 s, 0 s | 0 of 122 s, 1 of 63 s |
| the same | `gcc` | 0%, 0% | 17 / 27 ms, 18 / 25 ms | 114 s, 30 s | 18 of 50 s, 36 of 158 s |
| A relay that carries TCP only, 290 ms there and back at best, up to 50 seconds at worst | `steps` | 37%, 72% | 0.8 / 9 s, 3.8 / 34 s | all of it | – |
| the same | `gcc` | 64%, 75% | 2.8 / 12 s, 9.9 / 27 s | all but the first half minute | – |

On the first path nothing told them apart but how much the encoder was allowed. `steps`
climbed to its ceiling and stayed. `gcc` came down five times in six minutes, each time
to between 250 and 630 kbit/s, from 3 or 4 Mbit/s or from where it had got back to,
because it comes down to 0.85 of what is arriving and on a still screen that is next to
nothing; then it is 8% a second back. That was written down as something it does badly before it was run; what the run
adds is that on a screen someone programs on it is the usual case, not a rare one. What
this does not say is whether its way of telling a queue from a hold-up is better: the
path gave neither of them a queue.

The second path carries less than either will go down to. A relay that carries TCP loses
nothing and delivers late instead, so packets sent were acknowledged tens of seconds
after; both sat at 250 kbit/s throughout and neither showed more than three or four
frames a second. They fail differently. `steps` stops the stream (51 and 99 seconds of
the three minutes) and sends a few frames a second, so less goes into the queue. `gcc`
never stops and sends every frame: of 2151 and 2414 frames, 518 and 914 did not arrive
at all, and it began each stretch with half a minute at 2 Mbit/s, hearing nothing and
therefore changing nothing. On such a path the pacer is not what there is to mend: at 250
kbit/s a keyframe is most of a second's bits, one lost piece asks for another, and 38
were asked for in one half minute.

A third path, another evening: the client on a phone's hotspot, through a relay that
carries UDP, 260 ms there and back at best and the transport counting 3 to 4% lost.
Three minutes of each, `bbr` under both, and the same again an hour later.

| Strategy | Picture broken | Each still, middle / longest | Frames a picture came of | Sent |
|---|---|---|---|---|
| `steps` | 40%, 177 times; 30%, 124 times | 0.31 / 1.7 s; 0.32 / 3.9 s | 15.9 and 15.8 a second | 5.6 and 4.6 Mbit/s |
| `gcc` | 20%, 68 times; 15%, 50 times | 0.36 / 3.7 s; 0.45 / 2.2 s | 7.2 and 7.1 a second | 0.44 and 0.43 Mbit/s |

Here they differ, and the same way both times. `gcc` reads the path's delay and loss as
congestion and sits at or near its floor; `steps` spends half its time near its ceiling.
At about a tenth of the bitrate, `gcc` spent half as much time stalled and produced
fewer than half as many pictures per second. The viewer found `steps` less blurry and
easier to work with. Bitrate alone cannot measure sharpness. That feedback led to
recording still durations and counting the frames that produced a picture.

Both runs used keyframe repair. A viewer that misses a piece waits for the
next complete keyframe. Requesting one costs at least one round trip, about
0.3 seconds on this path. At 0.43 Mbit/s, a frame occupied a few datagrams.
At 5 Mbit/s it occupied twenty or thirty, increasing the chance that at least
one piece would go missing.

`gcc` with probing has run on this path for two stretches of 15 and 20 seconds and no
more, so nothing is said of it against the others. What those show: its first probes
found 10 Mbit/s within half a second, where `gcc` without them stayed under 0.5, and it
then sent at 7 Mbit/s with the picture still for two fifths of the time, 48 of 52
incomplete frames more than two pieces short. The second stretch ended with the client's
own connection going away for minutes; whether sending at that rate had a part in that
is not known, and `steps` had sent as much for longer before it.

The paths changed between runs. Two turns each give examples of how the pacers behave,
but do not establish a general ranking.

### On paths that are the same each time

```bash
cargo run --release -p yonda-direct --example weak_paths            # half a minute
cargo run --release -p yonda-direct --example weak_paths 20 steps/ltr gcc:probing=1/ltr:spare=0.5/none
```

The [bench](../crates/adapters/yonda-direct/examples/weak_paths.rs) runs the real session,
transport and client over a path made up between them, with a made-up encoder. For each
strategy it shows the middle one of three such paths by how long the picture stood still,
that is, had nothing new for 150 ms or longer. December 2026, 20 seconds each:

| Pacing, repair, transport | 260 ms, 3.5% lost | The same, in runs of 5 | 80 ms, 2% lost, 4 Mbit/s, hold-ups |
|---|---|---|---|
| `steps`, `keyframe`, `cubic` (the defaults then) | 100%, no pictures | 98%, 4 a second | 99%, 3 a second |
| `steps`, `keyframe`, `bbr` | 86%, 2 a second | 48%, 11 a second | 52%, 6 a second |
| `steps`, `ltr`, `bbr` | 99%, 3 a second | 34%, 7 a second | 38%, 8 a second |
| `steps`, `ltr:spare=0.5`, `none` | 5%, 19 a second | 23%, 16 a second | 16%, 17 a second |
| `gcc:probing=1`, `ltr:spare=0.5`, `none` | 14%, 26 a second | 17%, 25 a second | 14%, 27 a second |

On a path of 12 ms that loses nothing all of them showed 30 a second and never stood still.

#### A screen that rests

A screen that is worked on is still most of the time, and then all of it moves. `rests`
before the seconds makes the bench's screen do that: three seconds still, one and a half
scrolled, at up to 60 frames a second.

```bash
cargo run --release -p yonda-direct --example weak_paths rests 18 steps/ltr
```

On a path like a home network's (5 ms, one packet in a thousand lost, held up for 120 ms
every three seconds), 18 seconds each, December 2026:

| Defaults | While it scrolled | Stood still |
|---|---|---|
| `steps` from 2 Mbit/s to 30 frames a second, `keyframe`, `cubic` | 28 frames a second of 0.064 bits a pixel | 2.6% |
| `steps` as it is now, to 60 frames a second, `ltr`, `none` | 58 frames a second of 0.107 bits a pixel | 0% |

Three things were in the way, and a record of a real stream between two Macs on one
wireless network showed all three. `steps` learnt nothing while there was little to send,
so it scrolled at 3 Mbit/s on a network that carries fifty times that: now three frames
shown within 30 ms of being sent are taken for a local network, and it goes to 16 Mbit/s
at once. `cubic`'s window, which grows only while it is full, stayed at 19 to 33 kB: the
second keyframe of a stream did not fit, frames were left out, and the picture stood still
for 412 ms as the window opened. And 30 frames a second was the most that was asked for.
More than 30 are sent only where each still has 0.05 bits a pixel.

With the screen moving all the time, the defaults stood still for 2.5% of that path, 19% and
63% of the two relay paths and 15% of the hotspot. The 63% is the path that loses packets
in runs: `steps` climbs to all it carries there, and larger frames are hit more often. It
lay between 36 and 67% over three turns, and is the case to work on next.

On the real network, frames that followed another within 60 ms took more than 80 ms to be
shown in 4% of cases, and those after a longer rest in 13 to 16%, up to 437 ms. That the
wireless link dozes when little is sent is not the reason: a small packet every 50 ms made
no difference to how long the path took. What does is not known.

The three turns of one strategy can lie far apart where it does badly: `steps`, `ltr`, `bbr`
stood still for 31 to 98% of the second path. Those with spares and no second controller
stayed within 9 points on the first and third, and within 13 on the second. These paths are harder than
the relay above, where `steps` with `bbr` and keyframes was broken for 30 to 40%. The order
is what to take from this, not the numbers, and a strategy that does well here has yet to
do so on a real connection. Losses in runs remain the hard case: at a low rate a run takes a
whole frame, spares and all.

#### A far relay

When the Mac that was watching went from the home network to a phone's hotspot, its packets
went by a relay on another continent. Its record: 383 ms to hear of a frame at best, 661 in
the middle, over a second for a quarter of them, and only 20 of 157 within 40 ms of the
best. The connection lasted, but `steps` stayed at its least, 250 kbit/s and three frames a
second, of which it used 74 kbit/s: its frames were small, as little on the screen changed,
and unevenness of that kind was taken for a queue. Now frames that are small are sent as
often as they fit, and below 1 Mbit/s a path on which some frames still come straight
through is not taken for a full one.

The last of the bench's paths is made after that record. Over 22 to 24 seconds, three turns
each and measured more than once, a screen that rests had 3 to 5 frames a second there
before and 15 to 20 since; one that moves all the time had 3 to 4 before, and 4 to 11 since.
"Still" says little on it, since frames that far apart all count as that. On the 260 ms relay
a resting screen has more and sharper frames than before, and stands still a little more:
26 to 29% where it was 21 to 24%.

Without the limit of 1 Mbit/s the second rule was no good: on that same relay, always
moving, the picture stood still for 68% of the time, not 13%. Its queue is short, so some
frames come straight through however much is sent.

### Several windows at once

Each window has its own pacer. The viewer gives priority to the last visible window used.
With two visible, it sets a ceiling on the other's automatic rate. It starts at 250 kbit/s,
then uses a quarter of the smaller of the foreground target and recent sending rate,
rounded down in 250 kbit/s steps, between 250 kbit/s and 4 Mbit/s. Above 150 ms reported
delay the ceiling returns to 250 kbit/s. These are conservative starting values. Even on
a fast link a quiet foreground can leave a moving background at five frames a second.

The host applies the ceiling after pacing, before taking out sound and repair traffic.
It allows one frame per 50 kbit/s, at least one and at most 15 per second, never more
than the pacer asks for. It suppresses background probes. The foreground pacer runs as
usual. Switching windows or removing the limit needs no new capture. A bitrate chosen
by the viewer stays fixed. Each viewer coordinates only its own streams.

#### Comparing two moving windows

```bash
cargo run --release -p yonda-direct --example weak_paths pair 20
```

The [bench](../crates/adapters/yonda-direct/examples/weak_paths.rs) runs the same two
moving screens with independent pacing and then with the viewer's ceiling. Each row
shows the middle run by foreground median delay out of three, after four seconds of
warm-up and 20 seconds of measurement. The path has 40 ms round trip, up to 4 ms jitter
each way, 0.1% loss and 300 ms of queue. Both use `steps` and `ltr:spare=0.5`.
Frame delay is measured by the simulated viewer. The encoder and network are simulated,
with no audio, decoding, display or input. December 2026.

| Path | Foreground p50 / p95 ms, independent | With limit | Foreground fps before → after | Background fps before → after |
|---|---:|---:|---:|---:|
| 3 Mbit/s direct | 298 / 317 | 66 / 91 | 13.1 → 20.1 | 5.0 → 9.7 |
| 3 Mbit/s SSH | 349 / 1557 | 81 / 135 | 13.5 → 27.8 | 13.4 → 9.1 |
| 20 Mbit/s direct | 288 / 322 | 43 / 241 | 14.0 → 53.0 | 10.4 → 13.1 |
| 20 Mbit/s SSH | 39 / 1297 | 48 / 343 | 33.5 → 58.1 | 31.6 → 12.4 |

Runs vary. On the narrow direct path, one independent run showed no foreground frames
during measurement. With the limit, the three medians ranged from 64 to 77 ms. On the
wider SSH path median delay rose 9 ms while tail delay fell. The cost is less motion
in the background, especially over SSH.

#### Independent streams

With `windows` the bench opens several streams without coordination over one path,
using direct connections that share it or a single SSH connection.

```bash
cargo run --release -p yonda-direct --example weak_paths windows 20
```

The window that is worked in, whose picture moves all the time, beside others: 40 ms there and
back, one packet in a thousand lost, a queue of 300 ms, 20 seconds each, the middle of three
turns by delay, December 2026. The delay is that of a frame on its way, for half of them and for
95 in a hundred.

| Beside it | 3 Mbit/s, direct | 3 Mbit/s, SSH | 20 Mbit/s, direct | 20 Mbit/s, SSH |
|---|---|---|---|---|
| nothing | 44 / 319 ms, 5 a second, 0.3 Mbit/s | 61 / 1336 ms, 20 a second, 2.1 Mbit/s | 40 / 169 ms, 54 a second, 14.9 Mbit/s | 43 / 156 ms, 58 a second, 17.2 Mbit/s |
| one that moves | 302 / 322 ms, 5 a second, 0.2 Mbit/s | 148 / 1524 ms, 14 a second, 1.2 Mbit/s | 70 / 322 ms, 8 a second, 1.6 Mbit/s | 69 / 550 ms, 39 a second, 8.8 Mbit/s |
| three that move | 319 / 323 ms, 1 a second, 0.04 Mbit/s | 215 / 3958 ms, 6 a second, 0.9 Mbit/s | 37 / 200 ms, 29 a second, 3.6 Mbit/s | 41 / 235 ms, 30 a second, 4.1 Mbit/s |
| three that stand still | 61 / 265 ms, 18 a second, 1.3 Mbit/s | 73 / 147 ms, 23 a second, 2.3 Mbit/s | 41 / 167 ms, 54 a second, 14.8 Mbit/s | 43 / 163 ms, 58 a second, 16.9 Mbit/s |

Windows that stand still cost next to nothing, and one that is covered or minimized here is not
sent. At 3 Mbit/s one more that moves already more than doubles the delay, and over the direct
connection one turn in three showed no picture at all, with one other as with three. There the
streams together sent up to 11.6 Mbit/s into a path of 3, and up to 58 into one of 20: `steps`
goes by frames that were shown, and learns little where hardly any come through. The turns lie far
apart. This is why the viewer allows two windows and gives one of them priority.

The same with the app's own test pattern, which always changes, over a real `ssh` whose
connection was let through at 3 Mbit/s with 40 ms: the time until the host heard that a frame was
shown was 70 ms in the middle for one window, 0.5 to 1.3 seconds for two, and about 75 ms at a
third of the frames for four. At 20 Mbit/s it was 55 to 60 ms for one, two and four, each of
which needs 5 Mbit/s.

## What to read

For writing a pacer or judging one:

- Google Congestion Control: `draft-ietf-rmcat-gcc-02`; Carlucci, De Cicco, Holmer and
  Mascolo, "Analysis and Design of the Google Congestion Control for Web Real-time
  Communication", MMSys 2016.
- SCReAM: RFC 8298, and its second version, `draft-ietf-ccwg-rfc8298bis-screamv2`.
- NADA: RFC 8698.
- How such controllers are to be tested: RFC 8867 (test cases), RFC 8868 (criteria),
  RFC 8869 (wireless test cases).
- Playing back recorded paths: Netravali and others, "Mahimahi: Accurate Record-and-Replay
  for HTTP", USENIX ATC 2015.
- For the transport: CUBIC, RFC 9438; BBR, Cardwell and others, "BBR: Congestion-Based
  Congestion Control", ACM Queue 2016; LEDBAT, RFC 6817.
- Measuring a connection before sending on it, as Remote Desktop does: the auto-detect
  messages of MS-RDPBCGR (sections 2.2.14 and 3.3.5.14).
