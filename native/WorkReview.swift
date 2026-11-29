import Foundation

struct WorkReview: Decodable, Identifiable, Hashable, Sendable {
    struct Brief: Decodable, Hashable, Sendable {
        var changed: String
        var see: String
        var checked: String
        var by: String?
        var at: String?

        var atDate: Date? { at.flatMap(TimestampParser.date) }
    }

    struct Proof: Decodable, Hashable, Sendable {
        var pass: Int
        var fail: Int
        var pending: Int
    }

    struct PullRequest: Decodable, Hashable, Sendable {
        var url: String
        var number: Int?
        var title: String?

        var label: String {
            let words = [number.map { "#\($0)" }, title].compactMap { $0 }.joined(separator: " ")
            return words.isEmpty ? url : words
        }
    }

    let workItem: String
    let title: String
    var holder: String?
    var since: String?
    var submit: Int?
    var asked: String?
    var brief: Brief?
    var passed: String?
    var parent: String?
    var phase: String?
    var proof: Proof?
    var prs: [PullRequest]?
    var feature: Bool?
    var items: [WorkReview]?

    var id: String { workItem }
    var featureItems: [WorkReview] { feature == true ? items ?? [] : [] }

    static func featureSummary(_ count: Int) -> String {
        "\(count) \(count == 1 ? "item" : "items") in this feature, approved with it"
    }

    /// Taken from the batch the person read, so the daemon refuses a submit they never saw; nil when it lists none.
    static func submits(_ reviews: [WorkReview], workItems: [String], verdict: ReviewVerdict) -> [String: Int]? {
        var submits: [String: Int] = [:]
        func add(_ entry: WorkReview) {
            if let submit = entry.submit, submit > 0 { submits[entry.workItem] = submit }
        }
        for review in reviews {
            if workItems.contains(review.workItem) {
                add(review)
                if verdict == .approve { review.items?.forEach(add) }
            }
            for entry in review.items ?? [] where workItems.contains(entry.workItem) { add(entry) }
        }
        return workItems.allSatisfy { submits[$0] != nil } ? submits : nil
    }

    static func ids(_ reviews: [WorkReview]) -> Set<String> {
        Set(reviews.flatMap { [$0.workItem] + ($0.items ?? []).map(\.workItem) })
    }

    func qualified(_ qualify: (String) -> String) -> WorkReview {
        var review = self
        review.holder = holder.map(qualify)
        if let by = brief?.by { review.brief?.by = qualify(by) }
        review.items = items?.map { $0.qualified(qualify) }
        return review
    }
    var sinceDate: Date? { since.flatMap(TimestampParser.date) }

    static let briefLabels = (changed: "What changed for you", see: "How to see it", checked: "What was checked live, and how")
    static let noBrief = "No summary yet. Its agent has been asked to write one."

    var briefRows: [(label: String, text: String)] {
        guard let brief else { return [] }
        return [(Self.briefLabels.changed, brief.changed), (Self.briefLabels.see, brief.see), (Self.briefLabels.checked, brief.checked)]
    }

    var phaseLine: String? {
        guard let phase, !phase.isEmpty else { return nil }
        return "Phase: " + phase.prefix(1).uppercased() + phase.dropFirst()
    }

    var proofLine: String? {
        guard let proof else { return nil }
        let parts = [(proof.pass, "passed"), (proof.fail, "failed"), (proof.pending, "not run")].filter { $0.0 > 0 }.map { "\($0.0) \($0.1)" }
        return parts.isEmpty ? nil : "Checks: " + parts.joined(separator: ", ")
    }
}

enum ReviewVerdict: String, Sendable {
    case approve, reject
}

extension DecisionItem {
    var reviewItems: [WorkReview] { reviews ?? [] }

    var reviewTitle: String {
        if let projectName, !projectName.isEmpty { return projectName }
        return "Reviews"
    }

    var reviewHost: String? {
        guard let hostID, !hostID.isEmpty else { return nil }
        return hostID
    }
}

extension DecisionInbox {
    static func sendBackNote(_ note: String) -> String? {
        let words = note.trimmingCharacters(in: .whitespacesAndNewlines)
        return words.isEmpty ? nil : words
    }
}
