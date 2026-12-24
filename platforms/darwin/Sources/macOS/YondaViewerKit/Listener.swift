import Foundation
import CoreVideo
import os
import YondaCore
import YondaSupport
import YondaVideo

/// Hears from the connection on its reading thread, decodes video off the main thread, and
/// reports to its window on the main thread.
final class Listener: WindowObserver, @unchecked Sendable {
    /// Starts suspended so nothing is handled before `connection` is set.
    let events = DispatchQueue(label: "yonda.viewer.events")
    let attempt: UInt64
    weak var window: RemoteWindow?
    var connection: (any WindowConnectionProtocol)?
    private var shown = false
    private lazy var decoder = H264Decoder { [weak self] picture in
        if self?.shown == false {
            self?.shown = true
            debugLog("first picture \(CVPixelBufferGetWidth(picture))x\(CVPixelBufferGetHeight(picture))")
        }
        DispatchQueue.main.async { self?.window?.video.show(picture) }
    }

    private let heard = OSAllocatedUnfairLock(initialState: (last: Date(), steady: false))

    init(window: RemoteWindow, attempt: UInt64) {
        self.window = window
        self.attempt = attempt
        events.suspend()
    }

    private func onMain(_ update: @escaping (RemoteWindow) -> Void) {
        events.async { [weak self] in
            DispatchQueue.main.async {
                if let window = self?.window { update(window) }
            }
        }
    }

    func connected(hostname: String?) {
        onMain { [attempt] in $0.connected(attempt: attempt, hostname: hostname) }
    }

    func windows(windows: [WindowInfo]) {
        onMain { $0.listed(windows) }
    }

    func locked(isLocked: Bool) {
        onMain { $0.locked(isLocked) }
    }

    func opened(window: UInt32, width: UInt32, height: UInt32, codec: String) {
        onMain { shown in
            guard codec == "h264" else {
                shown.problem = "This host sends \(codec) pictures, which this app cannot show."
                shown.closeWindow()
                return
            }
            shown.opened(window: window, size: CGSize(width: Int(width), height: Int(height)))
        }
    }

    func frame(keyframe: Bool, timestampUs: UInt64, data: Data) {
        heard.withLock { $0.last = Date() }
        events.async {
            let decoded = self.decoder.decode(data, timestampUs: timestampUs)
            // What the host paces the stream by: that the frame got here and was dealt
            // with, whether or not a picture came of it.
            try? self.connection?.shown(timestampUs: timestampUs)
            if !decoded { try? self.connection?.requestKeyframe() }
        }
    }

    /// Sample both fields together. A frame or a stats report resets the interval.
    func activity() -> (steady: Bool, elapsed: TimeInterval) {
        heard.withLock { ($0.steady, Date().timeIntervalSince($0.last)) }
    }

    func stats(steady: Bool, delayMs: UInt32, bitrate: UInt32, sentBitrate: UInt32, framesPerSecond: UInt32) {
        heard.withLock {
            $0.last = Date()
            $0.steady = steady
        }
        onMain {
            $0.stats = StreamStats(
                delayMilliseconds: Int(delayMs), bitsPerSecond: Int(bitrate), sentBitsPerSecond: Int(sentBitrate),
                framesPerSecond: Int(framesPerSecond))
        }
    }

    func closed(reason: String) {
        onMain { $0.closed(reason: reason) }
    }

    func copied(clipboard: Clipboard) {
        onMain { $0.copiedThere(clipboard) }
    }

    func hears(can: Bool, problem: String?) {
        onMain { $0.hears(problem: can ? nil : problem) }
    }

    func acted(window: UInt32, what: String, came: ActCame, message: String?) {
        onMain { $0.acted(window: window, what: what, came: came, message: message) }
    }

    func audible() {
        onMain { $0.audible() }
    }

    func failed(message: String, code: String? = nil) {
        onMain { $0.failed(message: message, code: code) }
    }

    func disconnected(failure: ConnectionFailure?) {
        onMain { $0.disconnected(failure: failure) }
    }
}
