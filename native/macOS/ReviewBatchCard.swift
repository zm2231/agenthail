import SwiftUI

struct ReviewBatchCard: View {
    var model: AgenthailModel
    let item: DecisionItem
    @State private var notes: [String: String] = [:]
    @State private var failure: String?

    private var sending: Bool { model.decisionFeed.dismissing.contains(item.id) }

    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: DesktopSpace.l) {
                header
                if let failure = failure ?? model.decisionFeed.dismissFailures[item.id] {
                    Text(failure).font(.system(size: DesktopType.secondary)).foregroundStyle(DesktopPalette.failed)
                        .accessibilityIdentifier("review-failure")
                }
                if item.reviewItems.count > 1 {
                    Button("Approve all \(item.reviewItems.count)") { send(item.reviewItems, .approve) }
                        .buttonStyle(.borderedProminent)
                        .disabled(sending)
                        .accessibilityIdentifier("review-approve-all")
                }
                ForEach(item.reviewItems) { review in
                    entry(review)
                    if review.id != item.reviewItems.last?.id { Divider() }
                }
            }
            .frame(maxWidth: DesktopColumns.reading, alignment: .leading)
            .padding(DesktopSpace.xl)
        }
        .onChange(of: item.reviewItems) { _, reviews in
            let present = WorkReview.ids(reviews)
            notes = notes.filter { present.contains($0.key) }
        }
    }

    private var header: some View {
        VStack(alignment: .leading, spacing: DesktopSpace.xs) {
            Text(item.group.title)
                .font(.system(size: DesktopType.caption, weight: .semibold))
                .foregroundStyle(DesktopPalette.text2)
            Text(item.reviewTitle)
                .font(.system(size: DesktopType.display, weight: .semibold))
                .foregroundStyle(DesktopPalette.text)
                .lineLimit(1)
            HStack(spacing: DesktopSpace.xs) {
                Text(item.reason)
                if let since = item.sinceDate {
                    Text("·")
                    Text(since, format: .relative(presentation: .named))
                }
            }
            .font(.system(size: DesktopType.secondary))
            .foregroundStyle(DesktopPalette.text2)
        }
    }

    private func entry(_ review: WorkReview) -> some View {
        VStack(alignment: .leading, spacing: DesktopSpace.s) {
            Text(review.title)
                .font(.system(size: DesktopType.body, weight: .semibold))
                .foregroundStyle(DesktopPalette.text)
            if let asked = review.asked, !asked.isEmpty {
                labelled("What was asked", asked)
            }
            if let passed = review.passed, !passed.isEmpty {
                labelled("Why your lead passed this to you", passed)
            }
            if review.brief == nil {
                Text(WorkReview.noBrief)
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text2)
            } else {
                ForEach(review.briefRows, id: \.label) { row in labelled(row.label, row.text) }
            }
            if !review.featureItems.isEmpty {
                DisclosureGroup(WorkReview.featureSummary(review.featureItems.count)) {
                    VStack(alignment: .leading, spacing: DesktopSpace.m) {
                        ForEach(review.featureItems) { featureItem($0) }
                    }
                    .padding(.top, DesktopSpace.xs)
                }
                .font(.system(size: DesktopType.secondary))
                .foregroundStyle(DesktopPalette.text2)
                .accessibilityIdentifier("review-items-" + review.id)
            }
            DisclosureGroup("Details") { details(review) }
                .font(.system(size: DesktopType.secondary))
                .foregroundStyle(DesktopPalette.text2)
                .accessibilityIdentifier("review-details-" + review.id)
            TextField("What it still needs", text: note(review.id), axis: .vertical)
                .lineLimit(1...4)
                .textFieldStyle(.roundedBorder)
                .disabled(sending)
                .accessibilityIdentifier("review-note-" + review.id)
            HStack(spacing: DesktopSpace.s) {
                Button("Approve") { send([review], .approve) }
                    .disabled(sending)
                    .accessibilityIdentifier("review-approve-" + review.id)
                Button("Send back") {
                    if let words = DecisionInbox.sendBackNote(notes[review.id] ?? "") { send([review], .reject, note: words) }
                }
                .disabled(sending || DecisionInbox.sendBackNote(notes[review.id] ?? "") == nil)
                .help("Say what it still needs first")
                .accessibilityIdentifier("review-send-back-" + review.id)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("review-" + review.id)
    }

    private func featureItem(_ item: WorkReview) -> some View {
        VStack(alignment: .leading, spacing: DesktopSpace.xs) {
            Text([item.title, item.holder.map(model.sessionName)].compactMap { $0 }.joined(separator: " · "))
                .font(.system(size: DesktopType.secondary, weight: .semibold))
                .foregroundStyle(DesktopPalette.text)
            if let changed = item.brief?.changed, !changed.isEmpty {
                Text(changed)
                    .font(.system(size: DesktopType.secondary))
                    .foregroundStyle(DesktopPalette.text)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: DesktopSpace.s) {
                TextField("What it still needs", text: note(item.id))
                    .textFieldStyle(.roundedBorder)
                    .disabled(sending)
                    .accessibilityIdentifier("review-note-" + item.id)
                Button("Send back") {
                    if let words = DecisionInbox.sendBackNote(notes[item.id] ?? "") { send([item], .reject, note: words) }
                }
                .disabled(sending || DecisionInbox.sendBackNote(notes[item.id] ?? "") == nil)
                .help("Say what it still needs first")
                .accessibilityIdentifier("review-send-back-" + item.id)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("review-" + item.id)
    }

    private func labelled(_ label: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(label)
                .font(.system(size: DesktopType.meta, weight: .semibold))
                .foregroundStyle(DesktopPalette.text2)
            Text(text)
                .font(.system(size: DesktopType.body))
                .foregroundStyle(DesktopPalette.text)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
        }
    }

    private func details(_ review: WorkReview) -> some View {
        VStack(alignment: .leading, spacing: DesktopSpace.xs) {
            Text([review.workItem, review.holder.map(model.sessionName), review.sinceDate.map { "in review " + $0.formatted(.relative(presentation: .named)) }]
                .compactMap { $0 }.joined(separator: " · "))
                .textSelection(.enabled)
            if let parent = review.parent, !parent.isEmpty { Text("Part of " + parent) }
            if let phase = review.phaseLine { Text(phase) }
            if let proof = review.proofLine { Text(proof) }
            if let by = review.brief?.by {
                Text(["Summary by " + model.sessionName(by), review.brief?.atDate.map { $0.formatted(.relative(presentation: .named)) }].compactMap { $0 }.joined(separator: " · "))
            }
            ForEach(review.prs ?? [], id: \.url) { pr in
                if let url = URL(string: pr.url) {
                    Link(pr.label, destination: url)
                }
            }
        }
        .font(.system(size: DesktopType.secondary))
        .foregroundStyle(DesktopPalette.text2)
        .frame(maxWidth: .infinity, alignment: .leading)
        .padding(.top, DesktopSpace.xs)
    }

    private func note(_ id: String) -> Binding<String> {
        Binding(get: { notes[id] ?? "" }, set: { notes[id] = $0 })
    }

    private func send(_ reviews: [WorkReview], _ verdict: ReviewVerdict, note: String? = nil) {
        let workItems = reviews.map(\.workItem)
        Task {
            failure = await model.reviewWork(item, workItems: workItems, verdict: verdict, read: reviews, note: note)
            if failure == nil { for id in workItems { notes[id] = nil } }
        }
    }
}
