import Foundation

extension TimelineItem {
    var eventTitle: String {
        [title, status ?? ""].filter { !$0.isEmpty }.joined(separator: " · ")
    }

    var eventLine: String {
        let text = (shown.flatMap { $0.isEmpty ? nil : $0 } ?? self.text).trimmingCharacters(in: .whitespacesAndNewlines)
        return text.isEmpty ? eventTitle : "\(eventTitle): \(text)"
    }
}
