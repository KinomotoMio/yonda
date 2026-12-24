import Foundation
import YondaCore

/// What the person has said so far to the places they are walked through. It goes to the agent
/// as one answer, when they have been to all they want to go to.
struct Walk: Equatable, Sendable {
    struct Remark: Equatable, Sendable {
        /// Nil for good as it is.
        var words: String?
        var pointed: Pointed?
        var isGood = false
    }

    let count: Int
    /// Whether each place is answered. Otherwise they are only looked at, and the call is
    /// answered as a whole.
    let asksEach: Bool
    /// The place the person is at. Past the last one they can add something, and send it.
    private(set) var step = 0
    private(set) var remarks: [Int: Remark] = [:]
    /// What they say to all of it.
    private(set) var closing = ""

    init(count: Int, asksEach: Bool) {
        self.count = count
        self.asksEach = asksEach && count > 1
    }

    init(_ call: Call) {
        self.init(count: call.marks.count, asksEach: call.wants == .answer && call.options.isEmpty && call.versions.isEmpty)
    }

    var isAtEnd: Bool { asksEach && step == count }
    /// The place the person is at, if they are at one.
    var place: Int? { step < count ? step : nil }
    /// The words that belong in the field where the person is.
    var words: String { asksEach ? isAtEnd ? closing : remarks[step]?.words ?? "" : "" }

    func canGo(by steps: Int) -> Bool { (0...(asksEach ? count : max(0, count - 1))).contains(step + steps) }

    /// Goes to another place. What is written stays with the one it was written for.
    mutating func go(to next: Int, leaving words: String, pointed: Pointed? = nil) {
        keep(words, pointed)
        step = min(max(next, 0), asksEach ? count : max(0, count - 1))
    }

    /// Says that this place is good, or what is to be said to it, and goes on to the next one
    /// that has no answer.
    mutating func say(_ words: String?, pointed: Pointed? = nil) {
        guard asksEach, step < count else { return }
        if let words { keep(words, pointed) } else { remarks[step] = Remark(isGood: true) }
        step = (step + 1..<count).first { remarks[$0] == nil } ?? count
    }

    private mutating func keep(_ words: String, _ pointed: Pointed?) {
        guard asksEach else { return }
        guard step < count else { return closing = words }
        let words = words.trimmingCharacters(in: .whitespacesAndNewlines)
        let before = remarks[step]
        if !words.isEmpty || pointed != nil {
            remarks[step] = Remark(words: words.isEmpty ? nil : words, pointed: pointed ?? before?.pointed)
        } else if before?.isGood == false {
            remarks[step] = nil
        }
    }

    /// All of it as one answer. `missing` are the places that were not in the page.
    func answer(_ words: String, missing: Set<Int>) -> Answer {
        var answer = (words.isEmpty ? Saying.done() : .said(words)).answer
        guard asksEach else { return answer }
        answer.replies = (0..<count).compactMap { index in
            let mark = UInt32(index + 1)
            guard let remark = remarks[index] else {
                return missing.contains(index) ? nil : Reply(mark: mark, verdict: .setAside, words: nil)
            }
            return Reply(mark: mark, verdict: remark.isGood ? .good : .said, words: remark.said)
        }
        // Good as a whole only if they have seen all of it, and found all of it good.
        if answer.replies.count < count || answer.replies.contains(where: { $0.verdict != .good }) { answer.verdict = .said }
        return answer
    }
}

extension Walk.Remark {
    /// For the agent. An answer has room for one thing pointed at, and here each place may
    /// have one.
    fileprivate var said: String? {
        guard let pointed else { return words }
        let at = "[pointing at <\(pointed.element)>\(pointed.text.map { " “\($0)”" } ?? ""), selector \(pointed.selector)]"
        return [words, at].compactMap(\.self).joined(separator: " ")
    }
}
