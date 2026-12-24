import CoreVideo
import Foundation
import os
import YondaAudio
import YondaCore
import YondaSupport
import YondaVideo

/// `--probe`: everything the viewer does except drawing, for a script to check. Connects,
/// opens a window, decodes its frames, optionally clicks, saves the last picture, and says
/// what it saw.
final class Probe: WindowObserver, @unchecked Sendable {
    struct Options {
        var host = ""
        var sshArgs: [String] = []
        var remoteYonda: String?
        var window: UInt32 = 1
        var frames = 30
        var click: (x: Double, y: Double)?
        /// Say what the host reports about the stream, each time it does.
        var stats = false
        var savePath: String?
        var framesPerSecond: UInt32 = 30
        /// A rate for the host to hold to, instead of finding one.
        var bitrate: UInt32?
        /// Say once a second how old the newest picture is. Only means something when the
        /// host is this machine: its frames are stamped with its clock.
        var age = false
        /// The largest picture to ask for, as the app does for the room it has.
        var size: (width: UInt32, height: UInt32)?
        /// Have the host rest for this many seconds halfway through, as the app does when
        /// its window is covered.
        var rest: Double?
        /// Ask for sound too, and say what tone it is. It is played to nobody.
        var sound = false
    }

    private let options: Options
    /// Everything the host says is handled here, in order. Starts suspended so nothing is
    /// handled before `connection` is set.
    private let events = DispatchQueue(label: "yonda.viewer.probe")
    private var connection: WindowConnection?
    private var decoded = 0
    private var received = 0
    /// The stamp of the newest picture decoded, and how many were since the age was last said.
    private var newest: UInt64 = 0
    private var sinceSaid = 0
    private let started = Date()
    private var clicked = false
    private var asked = false
    private var lastPicture: CVPixelBuffer?
    /// Frames that came while the host was to rest, and when it was told to go on.
    private var cameAtRest: Int?
    private var woken: Date?
    private var told = false
    private var hasRested = false
    /// What the app plays sound with, on no device.
    private let nobody = NoDevice()
    private lazy var player = SoundPlayer(output: nobody)
    private let counts = OSAllocatedUnfairLock(initialState: (packets: 0, madeUp: 0, speeds: 0.0))
    /// The host said whether sound comes; and it was heard, or there is none to be.
    private var wasAnswered = false
    private var isSoundDone = false
    private lazy var decoder = H264Decoder { [unowned self] picture in
        self.lastPicture = picture
        self.decoded += 1
    }

    init(options: Options) {
        self.options = options
        events.suspend()
    }

    func run() -> Never {
        do {
            connection = try WindowConnection.connect(
                host: options.host, sshArgs: options.sshArgs, remoteYonda: options.remoteYonda, observer: self)
        } catch {
            fail(message(of: error))
        }
        events.resume()
        DispatchQueue.global().asyncAfter(deadline: .now() + 30 + (options.rest ?? 0)) {
            self.fail("gave up after 30 seconds")
        }
        dispatchMain()
    }

    private func fail(_ text: String) -> Never {
        printError(text)
        exit(1)
    }

    private func lit(in picture: CVPixelBuffer) -> Int? {
        (0..<4).first { TestPattern.color(ofQuarter: $0, in: picture)?.isClose(to: TestPattern.litColor) == true }
    }

    private func finishIfDone() {
        guard decoded >= options.frames, let picture = lastPicture, options.rest == nil || hasRested,
            !options.sound || isSoundDone
        else { return }
        if let click = options.click, lit(in: picture) != TestPattern.quarter(atX: click.x, y: click.y) { return }
        if let path = options.savePath, !writePNG(picture, to: path) { fail("could not save \(path)") }
        let quarters = (0..<4).map { index -> String in
            guard let color = TestPattern.color(ofQuarter: index, in: picture) else { return "?" }
            if color.isClose(to: TestPattern.litColor) { return "lit" }
            return color.isClose(to: TestPattern.quarterColors[index]) ? "pattern" : "other"
        }
        print("received \(received) frames, decoded \(decoded)")
        print("picture: \(CVPixelBufferGetWidth(picture))x\(CVPixelBufferGetHeight(picture))")
        print("quarters: \(quarters.joined(separator: " "))")
        connection?.disconnect()
        exit(0)
    }

    /// Counts what still comes a second after saying so: what was on its way is there by then.
    private func rest(for seconds: Double) {
        try? connection?.rest(resting: true)
        events.asyncAfter(deadline: .now() + 1) { self.cameAtRest = 0 }
        events.asyncAfter(deadline: .now() + 1 + seconds) {
            print("rest: \(self.cameAtRest ?? 0) frames in \(seconds) s")
            self.cameAtRest = nil
            self.woken = Date()
            try? self.connection?.rest(resting: false)
        }
    }

    /// Half a second as it would have been let out, and what was missing in it.
    private func heard(_ samples: [Float]) {
        let (packets, madeUp, speeds) = counts.withLock { $0 }
        // As it was captured: it may have been played a little faster, to catch up, or slower.
        let speed = speeds / Double(max(packets - madeUp, 1))
        let frequency = Tone.frequency(of: samples).map { "\(Int(($0 / speed / 10).rounded()) * 10) Hz" } ?? "no tone"
        // A wave goes through zero too, but does not stay there.
        let silent = zip(samples, samples.dropFirst(SoundFormat.channels)).count { $0 == 0 && $1 == 0 } / SoundFormat.channels
        let missing = Double(silent) / SoundFormat.sampleRate * 1000
        events.async {
            self.finishSound("\(frequency), \(madeUp) of \(packets) packets made up, \(Int(missing.rounded(.up))) ms missing")
        }
    }

    private func finishSound(_ text: String) {
        guard !isSoundDone else { return }
        player.stop()
        print("sound: \(text)")
        isSoundDone = true
        finishIfDone()
    }

    private func sayAge() {
        events.asyncAfter(deadline: .now() + 1) {
            let now = UInt64(Date().timeIntervalSince1970 * 1_000_000)
            let age = self.newest == 0 ? "-" : String((now - min(now, self.newest)) / 1000)
            print("t=\(Int(Date().timeIntervalSince(self.started)))s newest picture is \(age) ms old, \(self.sinceSaid) shown")
            self.sinceSaid = 0
            self.sayAge()
        }
    }

    // MARK: WindowObserver

    func connected(hostname: String?) {
        events.async {
            print("connected to \(hostname ?? self.options.host)")
            if self.options.age { self.sayAge() }
            // A host knows its displays by the list it last made, so ask for one first.
            do {
                if self.options.sound { try self.connection?.hear(on: true) }
                try self.connection?.list()
            } catch { self.fail(message(of: error)) }
        }
    }

    func locked(isLocked: Bool) {
        events.async {
            if isLocked, !self.asked { print("the host is locked") }
        }
    }

    func windows(windows: [WindowInfo]) {
        events.async {
            guard !self.asked else { return }
            self.asked = true
            do {
                try self.connection?.open(
                    window: self.options.window,
                    options: CaptureOptions(
                        maxWidth: self.options.size?.width, maxHeight: self.options.size?.height,
                        framesPerSecond: self.options.framesPerSecond, bitrate: self.options.bitrate))
            } catch { self.fail(message(of: error)) }
        }
    }

    func opened(window: UInt32, width: UInt32, height: UInt32, codec: String) {
        events.async {
            print("opened window \(window): \(width)x\(height) \(codec)")
            guard self.options.sound else { return }
            // Said right after this by a host that knows of sound.
            self.events.asyncAfter(deadline: .now() + 2) {
                if !self.wasAnswered { self.finishSound("this host sends none") }
            }
        }
    }

    func frame(keyframe: Bool, timestampUs: UInt64, data: Data) {
        events.async {
            self.received += 1
            if let came = self.cameAtRest { self.cameAtRest = came + 1 }
            let decoded = self.decoder.decode(data, timestampUs: timestampUs)
            try? self.connection?.shown(timestampUs: timestampUs)
            if decoded {
                self.newest = timestampUs
                self.sinceSaid += 1
            } else {
                try? self.connection?.requestKeyframe()
            }
            if let woken = self.woken, decoded {
                print("rest: first picture \(Int(Date().timeIntervalSince(woken) * 1000)) ms after waking\(keyframe ? ", a keyframe" : "")")
                self.woken = nil
                self.hasRested = true
            }
            if let rest = self.options.rest, !self.told, self.decoded >= self.options.frames / 2 {
                self.told = true
                self.rest(for: rest)
            }
            if let click = self.options.click, !self.clicked, self.decoded >= self.options.frames / 2 {
                self.clicked = true
                try? self.connection?.input(event: .pointerDown(x: click.x, y: click.y, button: 0, clicks: 1))
                try? self.connection?.input(event: .pointerUp(x: click.x, y: click.y, button: 0))
            }
            self.finishIfDone()
        }
    }

    func stats(steady: Bool, delayMs: UInt32, bitrate: UInt32, sentBitrate: UInt32, framesPerSecond: UInt32) {
        guard options.stats else { return }
        events.async {
            print("stats: delay \(delayMs) ms, sending \(sentBitrate / 1000) of \(bitrate / 1000) kbit/s at \(framesPerSecond) fps")
        }
    }

    func hears(can: Bool, problem: String?) {
        events.async {
            self.wasAnswered = true
            if !can { self.finishSound("none, \(problem ?? "not asked for")") }
        }
    }

    func acted(window: UInt32, what: String, came: ActCame, message: String?) {}

    func audible() {
        events.async {
            guard !self.isSoundDone, let connection = self.connection else { return }
            self.nobody.heard = { samples in self.heard(samples) }
            self.player.play {
                let turn = connection.nextSound()
                self.counts.withLock {
                    $0.packets += turn == .rest ? 0 : 1
                    $0.madeUp += turn == .conceal ? 1 : 0
                    if case .packet(_, let speed) = turn { $0.speeds += speed }
                }
                return turn
            }
        }
    }

    func closed(reason: String) {
        events.async { self.fail("the window's stream ended: \(reason)") }
    }

    func copied(clipboard: Clipboard) {}

    func failed(message: String, code: String?) {
        events.async { self.fail(message) }
    }

    func disconnected(failure: ConnectionFailure?) {
        events.async { self.fail("lost the connection: \(failure?.message ?? "closed")") }
    }
}

/// Takes sound as a device does, a piece each hundredth of a second, and lets none of it out.
private final class NoDevice: SoundOutput, @unchecked Sendable {
    private static let frames = 512
    private let queue = DispatchQueue(label: "yonda.viewer.probe.sound", qos: .userInteractive)
    private var timer: DispatchSourceTimer?
    /// Gets the half second after the first tenth in which there was something.
    var heard: (([Float]) -> Void)?

    func start(reading ring: SoundRing, changed: @escaping () -> Void) {
        let timer = DispatchSource.makeTimerSource(flags: .strict, queue: queue)
        let began = DispatchTime.now().uptimeNanoseconds
        var (left, right) = ([Float](repeating: 0, count: Self.frames), [Float](repeating: 0, count: Self.frames))
        var taken: UInt64 = 0, samples: [Float] = []
        let skipped = Int(SoundFormat.sampleRate / 10) * SoundFormat.channels
        let wanted = skipped + Int(SoundFormat.sampleRate / 2) * SoundFormat.channels
        timer.setEventHandler { [weak self] in
            let now = DispatchTime.now().uptimeNanoseconds
            while taken * 1_000_000_000 / UInt64(SoundFormat.sampleRate) <= now - began {
                ring.read(&left, &right, frames: Self.frames, at: now)
                taken += UInt64(Self.frames)
                if samples.isEmpty, !left.contains(where: { $0 != 0 }) { continue }
                if samples.count < wanted {
                    samples += zip(left, right).flatMap { [$0, $1] }
                    if samples.count >= wanted { self?.heard?(Array(samples[skipped..<wanted])) }
                }
            }
        }
        timer.schedule(deadline: .now(), repeating: .milliseconds(5), leeway: .milliseconds(1))
        self.timer = timer
        timer.resume()
    }

    func stop() {
        timer?.cancel()
        timer = nil
    }
}

/// `--probe --host <host> [--window <id>] [--frames <n>] [--click <x,y>] [--save <file.png>] [--stats]
/// [--fps <n>] [--bitrate <bits a second>] [--age] [--size <w>x<h>] [--rest <seconds>] [--sound]
/// [--ssh-arg <arg>]... [--remote-yonda <path>]`
public enum ProbeCommand {
    public static func run(_ arguments: Arguments) -> Never {
        var options = Probe.Options()
        options.host = arguments.value("--host") ?? ""
        options.sshArgs = arguments.values("--ssh-arg")
        options.remoteYonda = arguments.value("--remote-yonda")
        options.window = arguments.value("--window").flatMap(UInt32.init) ?? 1
        options.frames = arguments.value("--frames").flatMap(Int.init) ?? 30
        options.savePath = arguments.value("--save")
        options.stats = arguments.has("--stats")
        options.framesPerSecond = arguments.value("--fps").flatMap(UInt32.init) ?? 30
        options.bitrate = arguments.value("--bitrate").flatMap(UInt32.init)
        options.age = arguments.has("--age")
        options.sound = arguments.has("--sound")
        options.rest = arguments.value("--rest").flatMap(Double.init)
        if let size = arguments.value("--size")?.split(separator: "x").compactMap({ UInt32($0) }), size.count == 2 {
            options.size = (size[0], size[1])
        }
        if let parts = arguments.value("--click")?.split(separator: ",").compactMap({ Double($0) }), parts.count == 2 {
            options.click = (parts[0], parts[1])
        }
        guard !options.host.isEmpty else {
            printError("usage: --probe --host <host> [--window <id>] [--frames <n>] [--click <x,y>] [--save <file.png>]")
            exit(2)
        }
        Probe(options: options).run()
    }
}
