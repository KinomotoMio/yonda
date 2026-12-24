import Foundation
import SwiftUI

/// That something is waited for which comes back by itself, on glass over what stands meanwhile.
struct StillTrying: View {
    let words: Text

    var body: some View {
        HStack(spacing: 8) {
            ProgressView().controlSize(.small)
            words.lineLimit(2)
        }
        .font(.callout)
        .padding(.horizontal, 14)
        .padding(.vertical, 9)
        .glassEffect(.regular, in: .capsule)
    }
}

extension View {
    /// For what is known of another Mac that cannot be reached now. It stays where it is.
    func outOfReach(_ isOutOfReach: Bool) -> some View {
        opacity(isOutOfReach ? 0.55 : 1).animation(.smooth(duration: 0.35), value: isOutOfReach)
    }
}

extension Session {
    /// What is said of a Mac that cannot be reached.
    var unreachedWords: String { Self.unreachedWords(hostLabel, since: servers.outage.since, now: .now) }

    /// It is tried again for as long as it takes. After a while the person wants to know how long
    /// that has been, and not that it goes on.
    static func unreachedWords(_ host: String, since: Date?, now: Date) -> String {
        guard let since, now.timeIntervalSince(since) >= 30 * 60 else {
            return String(localized: "\(host) cannot be reached. Trying again…")
        }
        return String(localized: "\(host) cannot be reached since \(CallMenu.time(since)).")
    }
}
