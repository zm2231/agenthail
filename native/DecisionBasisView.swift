import SwiftUI
import WebKit

struct DecisionBasisActions {
    let comment: (_ text: String, _ quote: String, _ view: DecisionViewPin?) async -> String?
    let dismiss: (_ reason: String) async -> String?
    var draftChanged: (Bool) -> Void = { _ in }
    let loadView: (DecisionBasis.View) async throws -> String
}

struct DecisionBasisView: View {
    let request: SessionRequest
    let basis: DecisionBasis
    let actions: DecisionBasisActions
    var accent: AnyShapeStyle = AnyShapeStyle(.tint)
    @State private var draft = ""
    @State private var quote = ""
    @State private var onView: DecisionViewPin? = nil
    @State private var sending = false
    @State private var failure: String? = nil

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            header
            ForEach(basis.views, id: \.self) { view in viewPart(view) }
            intent
            ForEach(Array(basis.sections.enumerated()), id: \.offset) { _, section in
                part(section.title, quote: section.body) { Text(section.body).font(.body) }
            }
            if let work = basis.work, !work.assumptions.isEmpty {
                let lines = work.assumptions.map { "\($0.status.isEmpty ? "open" : $0.status)\($0.kill ? ", worthless if false" : ""): \($0.claim) (check: \($0.check))" }
                part("Assumptions", quote: lines.joined(separator: "; ")) { bullets(lines) }
            }
            if let missing = basis.work?.scopeMissing, !missing.isEmpty {
                Text("Scoping still misses: \(missing.joined(separator: ", "))").font(.footnote.weight(.semibold)).foregroundStyle(RoleStyle(.body))
            }
            let changed = basis.revisions.filter { $0.revision > 1 }.map { "Revision \($0.revision): \($0.changed)" }
            if !changed.isEmpty {
                section("What changed") { bullets(changed) }
            }
            if !basis.comments.isEmpty {
                section("Your comments · \(basis.openComments) open") { bullets(basis.comments.map(noteLine)) }
            }
            composer
        }
        .accessibilityIdentifier("decision-basis")
        .onChange(of: draft) { _, value in actions.draftChanged(!value.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty) }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text("\(basis.kindLabel) · revision \(basis.revision)\(basis.decider == "lead" ? " · the lead decides" : "")")
                .font(.caption.weight(.semibold)).foregroundStyle(RoleStyle(.muted))
            Text(basis.text).font(.headline)
            if !basis.recommendation.isEmpty {
                Text("Recommended: \(basis.recommendation)").font(.subheadline.weight(.medium))
            }
            bullets(basis.options.map { $0.does.isEmpty ? $0.label : "\($0.label): \($0.does)" })
            if !basis.current {
                Text("This is revision \(basis.revision); a newer one replaced it.").font(.footnote.weight(.semibold)).foregroundStyle(RoleStyle(.body))
            }
        }
    }

    @ViewBuilder private var intent: some View {
        if let intent = basis.intent {
            let said = intent.words.map(\.text) + intent.clauses
            if !said.isEmpty {
                part("What you asked for", quote: said.joined(separator: " ")) {
                    VStack(alignment: .leading, spacing: 4) { ForEach(Array(said.enumerated()), id: \.offset) { _, line in Text(line).italic() } }
                }
            }
            if !intent.preserves.isEmpty {
                part("What must not change", quote: intent.preserves.joined(separator: "; ")) { bullets(intent.preserves) }
            }
            if !intent.examples.isEmpty {
                let lines = intent.examples.map(exampleLine)
                part("Examples", quote: lines.joined(separator: "; ")) { bullets(lines) }
            }
        }
    }

    private func viewPart(_ view: DecisionBasis.View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack {
                Text("\(view.shownTitle) · version \(view.version)\(view.live ? " · live" : "")").font(.caption.weight(.semibold)).foregroundStyle(RoleStyle(.muted))
                Spacer()
                Button(onView == view.pin ? "Commenting on this" : "Comment on this") { onView = onView == view.pin ? nil : view.pin }
                    .font(.caption).buttonStyle(.borderless)
            }
            PinnedViewFrame(view: view, load: actions.loadView).frame(height: 320).clipShape(RoundedRectangle(cornerRadius: 10))
        }
    }

    private var composer: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Comment on a part above, or write a general comment. An open comment holds the decision until the asker revises it. To dismiss it, write the reason here.")
                .font(.footnote).foregroundStyle(RoleStyle(.muted))
            if !quote.isEmpty {
                HStack {
                    Text("On: “\(quote)”").font(.footnote).lineLimit(2)
                    Spacer()
                    Button("Clear") { quote = "" }.font(.footnote).buttonStyle(.borderless)
                }
            }
            if let onView {
                Text("On the view \(onView.name)").font(.footnote).foregroundStyle(RoleStyle(.muted))
            }
            TextField("Comment, or the reason you dismiss it", text: $draft, axis: .vertical)
                .lineLimit(2...6)
                .textFieldStyle(.roundedBorder)
                .disabled(sending)
                .accessibilityIdentifier("decision-comment-text")
            HStack {
                Button(sending ? "Sending…" : "Comment") { Task { await send() } }
                    .buttonStyle(.bordered)
                    .disabled(sending || trimmed.isEmpty)
                    .accessibilityIdentifier("decision-comment")
                Button("Dismiss with this reason") { Task { await dismiss() } }
                    .buttonStyle(.bordered)
                    .disabled(sending || trimmed.isEmpty)
                    .accessibilityIdentifier("decision-dismiss-reason")
            }
            if let failure {
                Label(failure, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(RoleStyle(.error))
            }
        }
    }

    private var trimmed: String { draft.trimmingCharacters(in: .whitespacesAndNewlines) }

    private func send() async {
        sending = true
        defer { sending = false }
        failure = await actions.comment(trimmed, quote, onView)
        if failure == nil { (draft, quote, onView) = ("", "", nil) }
    }

    private func dismiss() async {
        sending = true
        defer { sending = false }
        failure = await actions.dismiss(trimmed)
    }

    private func section<Content: View>(_ title: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.caption.weight(.semibold)).foregroundStyle(RoleStyle(.muted))
            content()
        }
    }

    private func part<Content: View>(_ title: String, quote anchor: String, @ViewBuilder content: () -> Content) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack {
                Text(title).font(.caption.weight(.semibold)).foregroundStyle(RoleStyle(.muted))
                Spacer()
                Button("Comment on this") { quote = String(anchor.trimmingCharacters(in: .whitespacesAndNewlines).prefix(500)) }
                    .font(.caption).buttonStyle(.borderless)
            }
            content()
        }
    }

    private func bullets(_ lines: [String]) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in Text("• \(line)").font(.body) }
        }
    }

    private func exampleLine(_ e: DecisionBasis.Example) -> String {
        var line = e.text
        if !e.expected.isEmpty { line += " → \(e.expected)" }
        for r in e.readings { line += "; if \(r.reading) then \(r.predicts)" }
        if e.proposed { line += " (proposed, not adopted)" }
        return line
    }

    private func noteLine(_ n: DecisionBasis.Note) -> String {
        var line = n.resolved ? "answered · " : ""
        if !n.quote.isEmpty { line += "“\(n.quote)” " }
        line += n.text
        if let v = n.view { line += " (on \(v.name) v\(v.version))" }
        return line
    }
}

struct PinnedViewFrame: View {
    let view: DecisionBasis.View
    let load: (DecisionBasis.View) async throws -> String
    @State private var html: String? = nil
    @State private var failure: String? = nil

    var body: some View {
        Group {
            if let html {
                PinnedWebView(html: html)
            } else if let failure {
                Text(failure).font(.footnote).foregroundStyle(RoleStyle(.muted)).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ProgressView().frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .task(id: view) {
            do { html = try await load(view) } catch { failure = AgenthailAPIError.userMessage(error) }
        }
    }
}

private func pinnedConfiguration() -> WKWebViewConfiguration {
    let configuration = WKWebViewConfiguration()
    configuration.websiteDataStore = .nonPersistent()
    return configuration
}

#if os(iOS)
private struct PinnedWebView: UIViewRepresentable {
    let html: String
    func makeUIView(context: Context) -> WKWebView {
        let view = WKWebView(frame: .zero, configuration: pinnedConfiguration())
        view.isOpaque = false
        view.loadHTMLString(html, baseURL: nil)
        return view
    }
    func updateUIView(_ view: WKWebView, context: Context) {}
}
#else
private struct PinnedWebView: NSViewRepresentable {
    let html: String
    func makeNSView(context: Context) -> WKWebView {
        let view = WKWebView(frame: .zero, configuration: pinnedConfiguration())
        view.loadHTMLString(html, baseURL: nil)
        return view
    }
    func updateNSView(_ view: WKWebView, context: Context) {}
}
#endif
