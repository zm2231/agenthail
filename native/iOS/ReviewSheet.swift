import SwiftUI

struct ReviewSheet: View {
    var model: AgenthailIOSModel
    let item: DecisionItem
    let done: () -> Void
    @State private var notes: [String: String] = [:]
    @State private var failure: String?
    @State private var settled: Set<String> = []
    @State private var lastSeen: DecisionItem?

    private var sending: Bool { model.decisionFeed.dismissing.contains(item.id) }
    private var live: DecisionItem? { model.decisionFeed.inbox.decisions.first { $0.id == item.id } }
    private var unanswered: String? { live == nil ? model.unansweredHost(of: item) : nil }
    private var current: DecisionItem? { live ?? (unanswered == nil ? nil : lastSeen ?? item) }
    private var shown: [WorkReview] { (current?.reviewItems ?? []).filter { !settled.contains($0.id) } }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Text(shown.isEmpty ? "Nothing left to review" : current?.reason ?? "").font(.footnote).foregroundStyle(PhonePalette.muted)
                    if let unanswered {
                        Label("\(unanswered) isn't answering, so this may be out of date.", systemImage: "wifi.exclamationmark").font(.footnote).foregroundStyle(PhonePalette.muted)
                            .accessibilityIdentifier("review-unanswered")
                    }
                    if let failure {
                        Label(failure, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(PhonePalette.failed)
                            .accessibilityIdentifier("review-failure")
                    }
                    if shown.count > 1 {
                        Button("Approve all \(shown.count)") { send(shown.map(\.workItem), .approve) }
                            .buttonStyle(.borderedProminent)
                            .disabled(sending)
                            .accessibilityIdentifier("review-approve-all")
                    }
                }
                ForEach(shown) { review in
                    Section { entry(review) } header: { Text(review.title).textCase(nil) }
                }
            }
            .phoneBackdrop(.pane)
            .navigationTitle(item.reviewTitle)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) { Button("Close", action: done) }
            }
        }
        .holdsDraft(notes.values.contains { !$0.isEmpty })
        .onChange(of: live, initial: true) { _, live in
            if let live { lastSeen = live }
        }
        .onChange(of: shown.isEmpty) { closeIfFinished() }
    }

    @ViewBuilder private func entry(_ review: WorkReview) -> some View {
        if let asked = review.asked, !asked.isEmpty {
            labelled("What was asked", asked)
        }
        if let passed = review.passed, !passed.isEmpty {
            labelled("Your lead asks you to decide", passed)
        }
        if review.brief == nil {
            Text(WorkReview.noBrief).font(.subheadline).foregroundStyle(PhonePalette.muted)
        } else {
            ForEach(review.briefRows, id: \.label) { row in labelled(row.label, row.text) }
        }
        DisclosureGroup("Details") { details(review) }
            .font(.subheadline)
            .accessibilityIdentifier("review-details-" + review.id)
        TextField("What it still needs", text: note(review.id), axis: .vertical)
            .lineLimit(1...4)
            .disabled(sending)
            .accessibilityIdentifier("review-note-" + review.id)
        HStack(spacing: 12) {
            Button("Approve") { send([review.workItem], .approve) }
                .buttonStyle(.borderedProminent)
                .accessibilityIdentifier("review-approve-" + review.id)
            Button("Send back") {
                if let words = DecisionInbox.sendBackNote(notes[review.id] ?? "") { send([review.workItem], .reject, note: words) }
            }
            .buttonStyle(.bordered)
            .disabled(DecisionInbox.sendBackNote(notes[review.id] ?? "") == nil)
            .accessibilityIdentifier("review-send-back-" + review.id)
        }
        .disabled(sending)
    }

    private func labelled(_ label: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label).font(.caption.weight(.semibold)).foregroundStyle(PhonePalette.muted)
            Text(text).font(.body).textSelection(.enabled)
        }
        .accessibilityElement(children: .combine)
    }

    private func details(_ review: WorkReview) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Text([review.workItem, review.holder.map(model.sessionName), review.sinceDate.map { "in review " + $0.formatted(.relative(presentation: .named)) }]
                .compactMap { $0 }.joined(separator: " · "))
            if let proof = review.proofLine { Text(proof) }
            ForEach(review.prs ?? [], id: \.url) { pr in
                if let url = URL(string: pr.url) { Link(pr.label, destination: url) }
            }
        }
        .font(.footnote)
        .foregroundStyle(PhonePalette.muted)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func closeIfFinished() {
        if shown.isEmpty && failure == nil && !sending && unanswered == nil { done() }
    }

    private func note(_ id: String) -> Binding<String> {
        Binding(get: { notes[id] ?? "" }, set: { notes[id] = $0 })
    }

    private func send(_ workItems: [String], _ verdict: ReviewVerdict, note: String? = nil) {
        Task {
            guard let current else { return }
            failure = await model.reviewWork(current, workItems: workItems, verdict: verdict, note: note)
            guard failure == nil else { return }
            for id in workItems { notes[id] = nil }
            settled.formUnion(workItems)
            closeIfFinished()
        }
    }
}
