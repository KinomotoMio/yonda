import AppKit
import CoreMedia
import Foundation
import ScreenCaptureKit
import YondaAudio
import YondaCore

/// Where sound comes from. Everything is called and calls back on the queue it was started on.
protocol SoundSource: AnyObject {
    /// `heard` gets interleaved samples and when the first was captured, in microseconds of
    /// this Mac's host clock. `started` is called once; without a reason it goes on until
    /// `stop`, or until `ended`.
    func start(
        on queue: DispatchQueue, heard: @escaping ([Float], Int64) -> Void, started: @escaping (String?) -> Void,
        ended: @escaping (String) -> Void)
    /// Only after `started`.
    func stop()
}

/// The sound of one capture, encoded and handed to the core from `init` until `stop`. It is a
/// stream of its own beside the picture's, so that neither muting nor a failure touches that.
final class SoundCapture: @unchecked Sendable {
    /// Where all its state lives.
    private let queue = DispatchQueue(label: "yonda.host.sound", qos: .userInteractive)
    private let encoder: OpusEncoder
    private let source: SoundSource
    private var blocks = SoundBlocks()
    private var hasStarted = false
    private var isOver = false

    /// Nil if there is no encoder. Returns at once; what goes wrong later the sink is told.
    init?(bitRate: Int, source: SoundSource, sink: FrameSink) {
        guard let encoder = OpusEncoder(bitRate: bitRate) else { return nil }
        self.encoder = encoder
        self.source = source
        queue.async { [self] in
            guard !isOver else { return }
            source.start(on: queue) { [weak self] in
                self?.send($0, at: $1, to: sink)
            } started: { [self] problem in
                hasStarted = problem == nil
                if let problem { return end(problem, to: sink) }
                // Not wanted any more by the time there was something to stop.
                if isOver { source.stop() }
            } ended: { [weak self] in
                self?.end($0, to: sink)
            }
        }
    }

    /// Whether it was still going, and so goes on at this rate.
    func setBitRate(_ bitRate: Int) -> Bool {
        queue.sync {
            if !isOver { encoder.setBitRate(bitRate) }
            return !isOver
        }
    }

    /// The sink hears nothing more once this returns.
    func stop() {
        queue.sync {
            guard !isOver else { return }
            isOver = true
            if hasStarted { source.stop() }
        }
    }

    private func send(_ samples: [Float], at: Int64, to sink: FrameSink) {
        guard !isOver else { return }
        // The core goes by the clock the pictures are stamped with.
        let ahead = Int64(hostClockMicroseconds()) - hostTimeMicroseconds()
        for block in blocks.add(samples, at: at) {
            guard let data = encoder.encode(block.samples) else { continue }
            sink.sound(
                number: block.number, timestampUs: UInt64(clamping: block.at + ahead), data: data,
                peak: Tone.peak(of: block.samples))
        }
    }

    private func end(_ reason: String, to sink: FrameSink) {
        guard !isOver else { return }
        isOver = true
        sink.soundEnded(reason: reason)
    }
}

func hostTimeMicroseconds() -> Int64 {
    CMTimeConvertScale(CMClockGetTime(CMClockGetHostTimeClock()), timescale: 1_000_000, method: .default).value
}

/// What sounds in a window or on a display, from ScreenCaptureKit. That knows sound by the
/// application it comes from: a window brings all of its application's, and a display that of
/// every application on this Mac.
final class ScreenSound: NSObject, SoundSource, SCStreamOutput, SCStreamDelegate, @unchecked Sendable {
    enum What {
        case window(SCContentFilter)
        case display(CGDirectDisplayID)
    }

    /// This app, and the one that only views. What they play came from another Mac, or from
    /// this one: sent on, it would go round and round.
    private static let yonda: Set<String> = ["io.github.kinomotomio.yonda", "io.github.kinomotomio.yonda.viewer"]

    static func isYonda(process: pid_t, bundle: String) -> Bool {
        process == ProcessInfo.processInfo.processIdentifier || yonda.contains(bundle)
    }

    private let what: What
    private var queue: DispatchQueue?
    private var stream: SCStream?
    private var heard: (([Float], Int64) -> Void)?
    private var ended: ((String) -> Void)?

    init(_ what: What) { self.what = what }

    func start(
        on queue: DispatchQueue, heard: @escaping ([Float], Int64) -> Void, started: @escaping (String?) -> Void,
        ended: @escaping (String) -> Void
    ) {
        (self.queue, self.heard, self.ended) = (queue, heard, ended)
        switch what {
        case .window(let filter): begin(filter, on: queue, started)
        case .display(let id):
            // Asked for anew: it may be long after the picture began, with other apps running.
            SCShareableContent.getExcludingDesktopWindows(true, onScreenWindowsOnly: false) { [self] content, error in
                queue.async { [self] in
                    guard let content, let display = content.displays.first(where: { $0.displayID == id }) else {
                        return started(error.map(ScreenWindowProvider.explain) ?? "that display is no longer connected")
                    }
                    let own = content.applications.filter {
                        Self.isYonda(process: $0.processID, bundle: $0.bundleIdentifier)
                    }
                    begin(SCContentFilter(display: display, excludingApplications: own, exceptingWindows: []), on: queue, started)
                }
            }
        }
    }

    private func begin(_ filter: SCContentFilter, on queue: DispatchQueue, _ started: @escaping (String?) -> Void) {
        let configuration = SCStreamConfiguration()
        configuration.capturesAudio = true
        configuration.excludesCurrentProcessAudio = true
        configuration.sampleRate = Int(SoundFormat.sampleRate)
        configuration.channelCount = SoundFormat.channels
        // There is no stream without a picture, so it is as little of one as can be.
        configuration.width = 2
        configuration.height = 2
        configuration.minimumFrameInterval = CMTime(value: 5, timescale: 1)
        configuration.showsCursor = false
        let stream = SCStream(filter: filter, configuration: configuration, delegate: self)
        self.stream = stream
        do {
            // Nobody looks at it, but the system complains of each frame that has nowhere to go.
            try stream.addStreamOutput(self, type: .screen, sampleHandlerQueue: queue)
            try stream.addStreamOutput(self, type: .audio, sampleHandlerQueue: queue)
        } catch {
            return started(ScreenWindowProvider.explain(error))
        }
        stream.startCapture { error in
            queue.async { started(error.map(ScreenWindowProvider.explain)) }
        }
    }

    func stop() {
        // Both are there until it has stopped: a last buffer may be on its way.
        stream?.stopCapture { [self, stream] _ in withExtendedLifetime((self, stream)) {} }
        stream = nil
    }

    func stream(_ stream: SCStream, didOutputSampleBuffer sampleBuffer: CMSampleBuffer, of type: SCStreamOutputType) {
        guard type == .audio, sampleBuffer.isValid, sampleBuffer.numSamples > 0,
            let format = sampleBuffer.formatDescription?.audioStreamBasicDescription,
            let samples = try? sampleBuffer.withAudioBufferList(body: { list, _ in interleaved(list, of: format) })
        else { return }
        let at = CMTimeConvertScale(sampleBuffer.presentationTimeStamp, timescale: 1_000_000, method: .default)
        heard?(samples, at.value)
    }

    func stream(_ stream: SCStream, didStopWithError error: Error) {
        queue?.async { self.ended?("it can no longer be captured (\(error.localizedDescription))") }
    }
}
