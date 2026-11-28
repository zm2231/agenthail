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
    private var current: DecisionItem { live ?? lastSeen ?? item }
    private var shown: [WorkReview] { current.reviewItems.filter { !settled.contains($0.round) } }

    var body: some View {
        NavigationStack {
            List {
                Section {
                    Text(shown.isEmpty ? "Nothing left to review" : current.reason).font(.footnote).foregroundStyle(PhonePalette.muted)
                    if live == nil {
                        Label("This batch isn't in your Inbox right now, so it can't be decided here. It may have been decided elsewhere, or its computer isn't answering.", systemImage: "arrow.clockwise").font(.footnote).foregroundStyle(PhonePalette.muted)
                            .accessibilityIdentifier("review-out-of-date")
                    }
                    if let failure {
                        Label(failure, systemImage: "exclamationmark.triangle").font(.footnote).foregroundStyle(PhonePalette.failed)
                            .accessibilityIdentifier("review-failure")
                    }
                    if shown.count > 1 && live != nil {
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
            guard let live else { return }
            lastSeen = live
            let present = WorkReview.ids(live.reviewItems)
            notes = notes.filter { present.contains($0.key) }
        }

    }

    @ViewBuilder private func entry(_ review: WorkReview) -> some View {
        if let asked = review.asked, !asked.isEmpty {
            labelled("What was asked", asked)
        }
        if let passed = review.passed, !passed.isEmpty {
            labelled("Why your lead passed this to you", passed)
        }
        if review.brief == nil {
            Text(WorkReview.noBrief).font(.subheadline).foregroundStyle(PhonePalette.muted)
        } else {
            ForEach(review.briefRows, id: \.label) { row in labelled(row.label, row.text) }
        }
        let items = review.featureItems.filter { !settled.contains($0.round) }
        if !items.isEmpty {
            DisclosureGroup(WorkReview.featureSummary(items.count)) {
                ForEach(items) { featureItem($0) }
            }
            .font(.subheadline)
            .accessibilityIdentifier("review-items-" + review.id)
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
        .disabled(sending || live == nil)
    }

    private func featureItem(_ item: WorkReview) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text([item.title, item.holder.map(model.sessionName)].compactMap { $0 }.joined(separator: " · ")).font(.subheadline.weight(.semibold))
            if let changed = item.brief?.changed, !changed.isEmpty {
                Text(changed).font(.footnote)
            }
            TextField("What it still needs", text: note(item.id), axis: .vertical)
                .lineLimit(1...3)
                .font(.footnote)
                .accessibilityIdentifier("review-note-" + item.id)
            Button("Send back") {
                if let words = DecisionInbox.sendBackNote(notes[item.id] ?? "") { send([item.workItem], .reject, note: words) }
            }
            .buttonStyle(.bordered)
            .disabled(DecisionInbox.sendBackNote(notes[item.id] ?? "") == nil)
            .accessibilityIdentifier("review-send-back-" + item.id)
        }
        .disabled(sending || live == nil)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("review-" + item.id)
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
            if let parent = review.parent, !parent.isEmpty { Text("Part of " + parent) }
            if let phase = review.phaseLine { Text(phase) }
            if let proof = review.proofLine { Text(proof) }
            if let by = review.brief?.by {
                Text(["Summary by " + model.sessionName(by), review.brief?.atDate.map { $0.formatted(.relative(presentation: .named)) }].compactMap { $0 }.joined(separator: " · "))
            }
            ForEach(review.prs ?? [], id: \.url) { pr in
                if let url = URL(string: pr.url) { Link(pr.label, destination: url) }
            }
        }
        .font(.footnote)
        .foregroundStyle(PhonePalette.muted)
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func note(_ id: String) -> Binding<String> {
        Binding(get: { notes[id] ?? "" }, set: { notes[id] = $0 })
    }

    private func send(_ workItems: [String], _ verdict: ReviewVerdict, note: String? = nil) {
        Task {
            guard let live else { return }
            failure = await model.reviewWork(live, workItems: workItems, verdict: verdict, note: note)
            guard failure == nil else { return }
            for id in workItems { notes[id] = nil }
            let entries = current.reviewItems.flatMap { [$0] + $0.featureItems }
            settled.formUnion(entries.filter { workItems.contains($0.workItem) }.map(\.round))
            if shown.isEmpty { done() }
        }
    }
}
