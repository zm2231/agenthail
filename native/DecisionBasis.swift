import Foundation

struct DecisionViewPin: Codable, Hashable, Sendable {
    let sessionId: String
    let name: String
    let version: Int
}

struct DecisionBasis: Decodable, Hashable {
    struct View: Decodable, Hashable {
        var sessionId = ""
        var name = ""
        var version = 0
        var title = ""
        var live = false

        var pin: DecisionViewPin { DecisionViewPin(sessionId: sessionId, name: name, version: version) }
        var shownTitle: String { title.trimmingCharacters(in: .whitespaces).isEmpty ? name : title }
    }

    struct Option: Decodable, Hashable {
        var label = ""
        var does = ""
    }

    struct Note: Decodable, Hashable {
        var id = ""
        var revision = 0
        var view: DecisionViewPin? = nil
        var quote = ""
        var text = ""
        var resolved = false
    }

    struct Revision: Decodable, Hashable {
        var revision = 0
        var changed = ""
    }

    struct Assumption: Decodable, Hashable {
        var claim = ""
        var check = ""
        var kill = false
        var status = ""
    }

    struct Work: Decodable, Hashable {
        var id = ""
        var text = ""
        var sections: [String: String] = [:]
        var assumptions: [Assumption] = []
        var scopeMissing: [String] = []
    }

    struct Reading: Decodable, Hashable {
        var reading = ""
        var predicts = ""
    }

    struct Example: Decodable, Hashable {
        var text = ""
        var expected = ""
        var readings: [Reading] = []
        var proposed = false
    }

    struct Words: Decodable, Hashable {
        var text = ""
    }

    struct Intent: Decodable, Hashable {
        var words: [Words] = []
        var clauses: [String] = []
        var preserves: [String] = []
        var examples: [Example] = []
    }

    var revision = 0
    var current = true
    var decides = ""
    var decider = ""
    var text = ""
    var recommendation = ""
    var options: [Option] = []
    var views: [View] = []
    var comments: [Note] = []
    var revisions: [Revision] = []
    var asker = ""
    var work: Work? = nil
    var intent: Intent? = nil

    static let sectionTitles: [(String, String)] = [
        ("problem", "The problem"), ("current-behavior", "How it works now"), ("before-after", "Before and after"), ("method", "Method"),
        ("dataset", "Dataset"), ("pilot", "Pilot"), ("cost", "Cost"), ("alternatives", "Alternatives"), ("prior-art", "Prior art"),
        ("authority", "Authority"), ("preserve", "What must not change"), ("examples", "Examples"), ("splitting-example", "Where two readings disagree"),
    ]

    var kindLabel: String {
        switch decides {
        case "spending": "Spending"
        case "user-facing": "Changes how you use it"
        case "feature": "New feature"
        case "intent": "What you meant"
        case "routine": "Routine"
        default: decides
        }
    }

    var openComments: Int { comments.filter { !$0.resolved }.count }

    var sections: [(title: String, body: String)] {
        guard let work else { return [] }
        let known = Set(Self.sectionTitles.map(\.0))
        let ordered = Self.sectionTitles.compactMap { key, title in work.sections[key].map { (title, $0) } }
        let rest = work.sections.keys.filter { !known.contains($0) }.sorted().map { ($0.replacingOccurrences(of: "-", with: " "), work.sections[$0] ?? "") }
        return ordered + rest
    }

    init() {}
}

struct DecisionAskEnvelope: Decodable, Hashable {
    var decision: DecisionBasis? = nil
}

extension KeyedDecodingContainer {
    func value<T: Decodable>(_ key: Key, _ fallback: T) throws -> T {
        try decodeIfPresent(T.self, forKey: key) ?? fallback
    }
}

extension DecisionBasis {
    private enum CodingKeys: String, CodingKey { case revision, current, decides, decider, text, recommendation, options, views, comments, revisions, asker, work, intent }

    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (revision, current, decides, decider) = (try c.value(.revision, 0), try c.value(.current, false), try c.value(.decides, ""), try c.value(.decider, ""))
        (text, recommendation, options, views) = (try c.value(.text, ""), try c.value(.recommendation, ""), try c.value(.options, []), try c.value(.views, []))
        (comments, revisions, asker) = (try c.value(.comments, []), try c.value(.revisions, []), try c.value(.asker, ""))
        (work, intent) = (try c.decodeIfPresent(Work.self, forKey: .work), try c.decodeIfPresent(Intent.self, forKey: .intent))
    }
}

extension DecisionBasis.View {
    private enum CodingKeys: String, CodingKey { case sessionId, name, version, title, live }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (sessionId, name, version, title, live) = (try c.value(.sessionId, ""), try c.value(.name, ""), try c.value(.version, 0), try c.value(.title, ""), try c.value(.live, false))
    }
}

extension DecisionBasis.Option {
    private enum CodingKeys: String, CodingKey { case label, does }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (label, does) = (try c.value(.label, ""), try c.value(.does, ""))
    }
}

extension DecisionBasis.Note {
    private enum CodingKeys: String, CodingKey { case id, revision, view, quote, text, resolved }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (id, revision, view) = (try c.value(.id, ""), try c.value(.revision, 0), try c.decodeIfPresent(DecisionViewPin.self, forKey: .view))
        (quote, text, resolved) = (try c.value(.quote, ""), try c.value(.text, ""), try c.value(.resolved, false))
    }
}

extension DecisionBasis.Revision {
    private enum CodingKeys: String, CodingKey { case revision, changed }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (revision, changed) = (try c.value(.revision, 0), try c.value(.changed, ""))
    }
}

extension DecisionBasis.Assumption {
    private enum CodingKeys: String, CodingKey { case claim, check, kill, status }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (claim, check, kill, status) = (try c.value(.claim, ""), try c.value(.check, ""), try c.value(.kill, false), try c.value(.status, ""))
    }
}

extension DecisionBasis.Work {
    private enum CodingKeys: String, CodingKey { case id, text, sections, assumptions, scopeMissing }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (id, text, sections) = (try c.value(.id, ""), try c.value(.text, ""), try c.value(.sections, [:]))
        (assumptions, scopeMissing) = (try c.value(.assumptions, []), try c.value(.scopeMissing, []))
    }
}

extension DecisionBasis.Reading {
    private enum CodingKeys: String, CodingKey { case reading, predicts }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (reading, predicts) = (try c.value(.reading, ""), try c.value(.predicts, ""))
    }
}

extension DecisionBasis.Example {
    private enum CodingKeys: String, CodingKey { case text, expected, readings, proposed }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (text, expected, readings, proposed) = (try c.value(.text, ""), try c.value(.expected, ""), try c.value(.readings, []), try c.value(.proposed, false))
    }
}

extension DecisionBasis.Words {
    private enum CodingKeys: String, CodingKey { case text }
    init(from decoder: Decoder) throws {
        text = try decoder.container(keyedBy: CodingKeys.self).value(.text, "")
    }
}

extension DecisionBasis.Intent {
    private enum CodingKeys: String, CodingKey { case words, clauses, preserves, examples }
    init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        (words, clauses, preserves, examples) = (try c.value(.words, []), try c.value(.clauses, []), try c.value(.preserves, []), try c.value(.examples, []))
    }
}
