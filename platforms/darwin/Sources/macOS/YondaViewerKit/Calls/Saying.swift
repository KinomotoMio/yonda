import Foundation
import YondaCore

/// What a person can say to a call without looking at a page.
struct Saying: Equatable, Sendable {
    var verdict: Verdict
    var words: String?
    var chosen: String?
    var cannot = false

    static func said(_ words: String) -> Saying { Saying(verdict: .said, words: some(words)) }
    /// One of the answers offered, and what they had to say to it.
    static func chose(_ option: String, _ words: String = "") -> Saying { Saying(verdict: .said, words: some(words), chosen: option) }
    static func done(_ words: String = "") -> Saying { Saying(verdict: .good, words: some(words)) }
    static func cannot(_ words: String = "") -> Saying { Saying(verdict: .said, words: some(words), cannot: true) }
    /// They have seen what an agent only wanted them to know.
    static let noted = Saying(verdict: .good)
    static let setAside = Saying(verdict: .setAside)

    var answer: Answer {
        Answer(
            at: UInt64(Date().timeIntervalSince1970), verdict: verdict, words: words, chosen: chosen, cannot: cannot, seen: nil,
            pointed: nil, picture: nil)
    }

    private static func some(_ words: String) -> String? {
        let words = words.trimmingCharacters(in: .whitespacesAndNewlines)
        return words.isEmpty ? nil : words
    }
}

/// When to tell a person again who said not now.
enum Later: CaseIterable {
    case soon, hour, morning

    /// In a while from `now`, in seconds.
    func seconds(from now: Date = Date(), in calendar: Calendar = .current) -> UInt64 {
        switch self {
        case .soon: return 15 * 60
        case .hour: return 60 * 60
        case .morning:
            let nine = calendar.nextDate(after: now, matching: DateComponents(hour: 9, minute: 0), matchingPolicy: .nextTime)
            return UInt64(max(60, (nine ?? now.addingTimeInterval(12 * 60 * 60)).timeIntervalSince(now)))
        }
    }
}
