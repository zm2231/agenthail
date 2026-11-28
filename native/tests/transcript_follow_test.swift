@testable import AgenthailHelpers
import AppKit
import SwiftUI

final class SelectedText: NSView {
    @objc var hasSelectedText = true
}

struct Row: Identifiable {
    let id: String
    let lines: Int
}

@MainActor
final class Feed: ObservableObject {
    @Published var transcript = "A"
    @Published var rows: [Row] = []
    @Published var inset: CGFloat = 100
    @Published var header: CGFloat = 44
    var merged: Set<String> = []
    @Published var usesTail = false
    var covers = false
    var following = true
    let hold = TranscriptSelectionHold()
    var eager = 0
    var crossed = 0
    var flips = 0
    var leftAt: CGFloat?
}

@MainActor var renders: [String: Int] = [:]
@MainActor var appears: [String: Int] = [:]
@MainActor var shownOpen: [String: Bool] = [:]
@MainActor var rowTops: [String: CGFloat] = [:]
@MainActor var rowHeights: [String: CGFloat] = [:]
@MainActor var seenGeometry: [String] = []
@MainActor var reported: (offset: CGFloat, content: CGFloat)?
@MainActor var live: Set<String> = []
@MainActor let rowMemory = TranscriptRowMemory()
@MainActor weak var watched: Feed?
@MainActor let readerTops = TranscriptRowTops()
@MainActor var wheelRoute = ""
@MainActor var lowestReported = CGFloat.infinity
@MainActor var stallAfterGrowth: (above: CGFloat, seconds: Double)?

@MainActor func busy(_ seconds: Double) {
    let end = Date().addingTimeInterval(seconds)
    while Date() < end {}
}

func rows(_ prefix: String, _ count: Int) -> [Row] {
    (0..<count).map { Row(id: "\(prefix)\($0)", lines: 1 + ($0 * 7) % 9) }
}

struct Transcript: View {
    @ObservedObject var feed: Feed
    @State private var position = ScrollPosition(edge: .bottom)
    @State private var following = true
    @State private var layout = TranscriptTailLayout()
    @State private var tailRevision = 0

    var body: some View {
        let ids = feed.rows.map(\.id)
        let _ = tailRevision
        let split = feed.usesTail ? layout.tail.split(ids, in: feed.transcript) : ids.count
        let _ = feed.eager = ids.count - split
        let _ = feed.crossed = max(feed.crossed, layout.tail.crossed)
        ScrollView {
            VStack(alignment: .leading, spacing: 0) {
                LazyVStack(alignment: .leading, spacing: 0) {
                    ForEach(feed.rows.prefix(split)) { row in
                        RowView(row: row)
                            .padding(.top, 20)
                            .reportsTop(row.id, to: readerTops)
                    }
                }
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(feed.rows.dropFirst(split)) { row in
                        RowView(row: row)
                            .padding(.top, 20)
                            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(TranscriptRows.contentSpace)) } action: {
                                layout.rows[row.id] = $0
                                cover(ids)
                            }
                            .onDisappear { layout.rows[row.id] = nil }
                            .reportsTop(row.id, to: readerTops)
                    }
                }
            }
            .padding(24)
            .coordinateSpace(.named(TranscriptRows.contentSpace))
            .background { TranscriptSelectionAnchor(hold: feed.hold) }
            .background { TranscriptClipAnchor().frame(width: 0, height: 0) }
            .environment(\.transcriptRows, TranscriptRows(memory: rowMemory, session: feed.transcript))
        }
        .onScrollGeometryChange(for: Bool.self) { geometry in
            layout.visible = geometry.visibleRect
            reported = (geometry.contentOffset.y, geometry.contentSize.height)
            lowestReported = min(lowestReported, geometry.contentOffset.y)
            // Queued behind the work this pass schedules, so the main thread is busy after a page lands and before its restores run.
            if let stall = stallAfterGrowth, geometry.contentSize.height > stall.above {
                stallAfterGrowth = nil
                DispatchQueue.main.async { busy(stall.seconds) }
            }
            seenGeometry.append(String(format: "%.3f offset %.0f content %.0f visible maxY %.0f insets %.0f/%.0f end %.0f", Date().timeIntervalSince1970.truncatingRemainder(dividingBy: 100), geometry.contentOffset.y, geometry.contentSize.height, geometry.visibleRect.maxY, geometry.contentInsets.top, geometry.contentInsets.bottom, geometry.contentSize.height - (geometry.visibleRect.maxY - geometry.contentInsets.bottom)))
            if seenGeometry.count > 12 { seenGeometry.removeFirst() }
            return true
        } action: { _, _ in cover(ids) }
        .onChange(of: "\(feed.transcript)|\(ids.count)|\(ids.last ?? "")", initial: true) {
            guard feed.usesTail else { return }
            layout.tail.update(ids, in: feed.transcript, rows: layout.rows, visible: layout.visible, following: following) { feed.hold.held(over: $0, buttons: 0) }
        }
        .onChange(of: feed.rows.first?.id, initial: true) { readerTops.first = feed.rows.first?.id }
        .transcriptFollow(feed.transcript, leadingRow: feed.rows.first?.id, hasRow: { id in feed.merged.contains(id) || feed.rows.contains { $0.id == id } }, rows: readerTops, position: $position, following: $following)
        .safeAreaInset(edge: .top, spacing: 0) { Color.gray.frame(height: feed.header) }
        .safeAreaInset(edge: .bottom, spacing: 0) { Color.gray.frame(height: feed.inset) }
        .onScrollPhaseChange { _, new in
            layout.scrolling = new == .interacting || new == .decelerating
            if !layout.scrolling { cover(ids) }
        }
        .onChange(of: following) {
            feed.following = following
            feed.flips += 1
            if !following { feed.leftAt = reported?.offset }
            seenGeometry.append(String(format: "%.3f following %@", Date().timeIntervalSince1970.truncatingRemainder(dividingBy: 100), following ? "on" : "off"))
            if seenGeometry.count > 12 { seenGeometry.removeFirst() }
        }
        .onReceive(NotificationCenter.default.publisher(for: .jumpToLatest)) { _ in
            scrollToLatest($position, following: $following, latest: feed.rows.last?.id)
        }
    }
}

extension Transcript {
    // As the desktop transcript does: while following, rows join the eager tail until its top reaches the top of the view.
    private func cover(_ ids: [String]) {
        guard feed.usesTail, feed.covers, following, layout.tail.cover(ids, in: feed.transcript, rows: layout.rows, visible: layout.visible, resting: !layout.scrolling) else { return }
        tailRevision &+= 1
    }
}

struct RowView: View {
    let row: Row
    @State private var opened: RowChoice<Bool>?
    @Environment(\.transcriptRows) private var memory
    @Environment(\.holdTranscriptPlace) private var holdPlace

    var body: some View {
        let _ = renders[row.id, default: 0] += 1
        let expanded = memory.current(opened) ?? memory.isOpen(row.id) ?? false
        let _ = shownOpen[row.id] = expanded
        Text(String(repeating: "transcript line\n", count: row.lines + (expanded ? 30 : 0)) + row.id)
            .frame(maxWidth: .infinity, alignment: .leading)
            .onGeometryChange(for: CGFloat.self) { $0.frame(in: .named(TranscriptRows.contentSpace)).minY } action: { rowTops[row.id] = $0 }
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { rowHeights[row.id] = $0 }
            .onAppear {
                appears[row.id, default: 0] += 1
                live.insert(row.id)
            }
            .onDisappear { live.remove(row.id) }
            .onReceive(NotificationCenter.default.publisher(for: .toggleRow)) { note in
                guard note.object as? String == row.id else { return }
                holdPlace()
                opened = memory.choice(!expanded)
                memory.set(row.id, open: !expanded)
            }
            .onReceive(NotificationCenter.default.publisher(for: .collapseRow)) { note in
                guard note.object as? String == row.id else { return }
                opened = memory.choice(false)
                memory.set(row.id, open: false)
            }
            .background {
                if row.id == "Zc98" { RevealOnCollapse(id: row.id) }
            }
    }
}

struct RevealOnCollapse: View {
    let id: String
    @Environment(\.revealRow) private var revealRow

    var body: some View {
        Color.clear.onReceive(NotificationCenter.default.publisher(for: .collapseRow)) { note in
            guard note.object as? String == id else { return }
            revealRow(Binding(get: { rowTops[id] ?? 0 }, set: { _ in }))
        }
    }
}

extension Notification.Name {
    static let jumpToLatest = Notification.Name("jumpToLatest")
    static let toggleRow = Notification.Name("toggleRow")
    static let collapseRow = Notification.Name("collapseRow")
}

@main
struct TranscriptFollowTest {
    @MainActor
    static func main() {
        _ = NSApplication.shared
        // A busy app stalls the main thread between layout passes; AGENTHAIL_TEST_STALL_MS runs every case under random stalls up to that long.
        if let stall = ProcessInfo.processInfo.environment["AGENTHAIL_TEST_STALL_MS"].flatMap(Double.init), stall > 0 {
            Timer.scheduledTimer(withTimeInterval: 0.07, repeats: true) { _ in MainActor.assumeIsolated { busy(Double.random(in: 0...stall) / 1000) } }
        }
        let feed = Feed()
        watched = feed
        let hosting = NSHostingView(rootView: Transcript(feed: feed))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 800, height: 600), styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.alphaValue = 0
        window.ignoresMouseEvents = true
        window.contentView = hosting
        spin(0.2)
        let scroll = scrollView(in: hosting)!

        feed.rows = rows("A", 60)
        spin(0.5)
        expectBottom(scroll, "a transcript whose first page loads after it opens shows the live edge")

        feed.transcript = "B"
        feed.rows = []
        spin(0.1)
        feed.rows = rows("B", 60)
        spin(0.5)
        expectBottom(scroll, "switching to a transcript that loads after the switch shows the live edge")

        feed.transcript = "C"
        feed.rows = rows("C", 40)
        spin(0.1)
        feed.rows = rows("C", 60)
        spin(0.5)
        expectBottom(scroll, "switching to a cached transcript that then refreshes shows the live edge")

        move(scroll, to: 200)
        feed.rows += rows("Cn", 3)
        spin(0.5)
        expect(offset(scroll) == 200 && !feed.following, "a reader who scrolled up stays put when new rows arrive, got offset \(offset(scroll))")

        move(scroll, to: 400)
        let fromBottom = gap(scroll)
        feed.rows = rows("Co", 10) + feed.rows
        expectEventually(abs(gap(scroll) - fromBottom) < 2, "loading earlier rows keeps the reader's place, distance from bottom \(fromBottom) became \(gap(scroll))")
        spin(0.6)
        expect(abs(gap(scroll) - fromBottom) < 2, "the reader's place holds after earlier rows settle, distance from bottom \(fromBottom) became \(gap(scroll))")

        move(scroll, to: 500)
        feed.rows = rows("Cr", 70)
        expectEventually(offset(scroll) == 500 && !feed.following, "a page that replaces the rows leaves an up-scrolled reader where they were, got offset \(offset(scroll))")
        spin(0.6)
        expect(offset(scroll) == 500 && !feed.following, "an up-scrolled reader stays put after a replaced page settles, got offset \(offset(scroll))")

        move(scroll, to: 300)
        feed.rows = rows("Cq", 10) + feed.rows
        feed.transcript = "C2"
        feed.rows = rows("C2", 50)
        spin(0.8)
        expectBottom(scroll, "switching while earlier rows were being placed in the previous transcript shows the new live edge")

        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(0.8)
        expectBottom(scroll, "jump to latest reaches the bottom")

        feed.rows += rows("Cm", 3)
        spin(0.5)
        expectBottom(scroll, "a following reader sees new rows")

        feed.inset = 260
        spin(0.4)
        expectBottom(scroll, "a following reader stays at the bottom when the composer grows")
        feed.inset = 100
        spin(0.4)

        move(scroll, to: 300)
        feed.transcript = "D"
        feed.rows = []
        spin(0.1)
        feed.rows = rows("D", 80)
        spin(0.6)
        expectBottom(scroll, "switching after scrolling up in another transcript shows the live edge")

        feed.transcript = "E"
        feed.rows = rows("E", 600)
        spin(0.6)
        expectBottom(scroll, "a long transcript opens at the live edge")
        move(scroll, to: 0)
        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(1.0)
        expectBottom(scroll, "jump to latest from the top of a long lazy transcript reaches the bottom")

        move(scroll, to: 0)
        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(0.08)
        feed.rows += rows("Ej", 2)
        spin(0.08)
        feed.rows += rows("Ek", 2)
        spin(1.0)
        expectBottom(scroll, "jump to latest reaches the bottom when rows arrive during the jump")

        feed.transcript = "G"
        feed.rows = []
        spin(0.1)
        feed.rows = rows("G", 4)
        spin(0.3)
        for page in 0..<4 {
            feed.rows = rows("Gp\(page)-", 20) + feed.rows
            spin(0.35)
        }
        expectBottom(scroll, "a short transcript that fills the viewport with earlier pages stays at the live edge")

        for index in 0..<5 {
            feed.rows += rows("Es\(index)-", 1)
            spin(0.15)
        }
        spin(0.4)
        expectBottom(scroll, "a following reader sees streamed rows")

        feed.transcript = "H"
        feed.rows = rows("H", 40)
        spin(0.6)
        expectBottom(scroll, "a fresh transcript shows the live edge")
        let pinned = offset(scroll)
        NotificationCenter.default.post(name: .toggleRow, object: "H38")
        spin(0.6)
        expect(abs(offset(scroll) - pinned) < 2 && !feed.following, "expanding a row while following keeps it where it was clicked, offset \(pinned) became \(offset(scroll))")
        NotificationCenter.default.post(name: .toggleRow, object: "H38")
        spin(0.6)
        expect(abs(offset(scroll) - pinned) < 2, "collapsing it again keeps it where it was clicked, offset \(pinned) became \(offset(scroll))")

        feed.transcript = "K"
        feed.rows = rows("K", 3)
        spin(0.4)
        NotificationCenter.default.post(name: .toggleRow, object: "K1")
        spin(0.4)
        move(scroll, to: 0)
        expect(!feed.following, "a reader scrolled to the top of an expanded row is not following")
        NotificationCenter.default.post(name: .toggleRow, object: "K1")
        spin(0.6)
        expect(feed.following, "when everything fits after collapsing, there is nothing to jump to")

        feed.transcript = "R"
        feed.rows = rows("R", 40)
        spin(0.6)
        expectBottom(scroll, "a fresh transcript shows the live edge")
        let before = renders["R35", default: 0]
        move(scroll, to: offset(scroll) - 150)
        spin(0.3)
        expect(!feed.following, "a reader who scrolled up a little is not following")
        expect(renders["R35", default: 0] == before, "leaving the live edge does not redraw rows that stayed on screen, R35 drew \(renders["R35", default: 0] - before) more times")

        feed.transcript = "L"
        feed.rows = rows("L", 60)
        spin(0.6)
        expectBottom(scroll, "a fresh transcript shows the live edge")
        // A lazy stack that re-measures rows can put the offset back within the same layout pass that anchored a resize to the bottom.
        let held = offset(scroll)
        feed.rows += rows("Lg", 3)
        hosting.layoutSubtreeIfNeeded()
        scroll.contentView.scroll(to: NSPoint(x: 0, y: held))
        scroll.reflectScrolledClipView(scroll.contentView)
        hosting.layoutSubtreeIfNeeded()
        spin(0.5)
        feed.rows += rows("Lh", 2)
        spin(0.5)
        expectBottom(scroll, "layout that moves the offset while a resize settles does not stop following")
        expect(feed.following, "layout that moves the offset while a resize settles leaves the reader following")

        feed.transcript = "M"
        feed.rows = rows("M", 600)
        spin(0.6)
        move(scroll, to: 0)
        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(0.05)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: 3000))
        scroll.reflectScrolledClipView(scroll.contentView)
        spin(1.5)
        expect(!feed.following || abs(gap(scroll)) < 2, "a view at rest away from the bottom is not following, so Jump to latest shows; following=\(feed.following) gap=\(Int(gap(scroll)))")

        feed.usesTail = true
        feed.transcript = "T"
        feed.rows = rows("T", 200)
        spin(0.6)
        expectBottom(scroll, "a transcript with an eager tail opens at the live edge")
        expect(feed.following, "opening with an eager tail keeps following")
        expect(feed.eager == TranscriptTail.rows, "the tail opens with its fixed row count, got \(feed.eager)")

        for index in 0..<60 {
            feed.rows += rows("Ts\(index)-", 1)
            spin(0.05)
        }
        spin(0.5)
        expectBottom(scroll, "rows streamed into an eager tail stay followed")
        expect(feed.following, "streaming into an eager tail keeps following")
        expect(feed.eager < 30, "the tail hands rows above the viewport to the lazy stack while following, got \(feed.eager)")

        move(scroll, to: 0)
        spin(0.3)
        for index in 0..<30 {
            feed.rows += rows("Tr\(index)-", 1)
            spin(0.05)
        }
        spin(0.5)
        expect(offset(scroll) == 0 && !feed.following, "a reader who scrolled up stays put when rows join the tail, got offset \(offset(scroll))")
        expect(feed.eager <= TranscriptTail.rows + TranscriptTail.slack, "rows streamed while away join the lazy stack, at most the newest rows, a batch short of the slack and the row whose move renders next, eager \(feed.eager)")

        jumpLandsOnNewest(scroll, feed, "jump to latest after streaming while away")
        nearTheEnd(scroll, feed)
        returnMidStream(scroll, feed)
        heldSelection(scroll, feed)
        readerRowStays(scroll, feed)
        approachTheEnd(scroll, feed)

        feed.transcript = "U"
        feed.rows = rows("U", 200)
        spin(0.6)
        expectBottom(scroll, "switching transcripts with an eager tail shows the live edge")
        expect(feed.eager == TranscriptTail.rows, "a switch opens a new tail by the rule, got \(feed.eager)")

        feed.transcript = "X"
        feed.rows = rows("X", 200)
        spin(0.6)
        NotificationCenter.default.post(name: .toggleRow, object: "X198")
        spin(0.4)
        expect(shownOpen["X198"] == true, "a row in the tail expands")
        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(0.8)
        for index in 0..<40 {
            feed.rows += rows("Xs\(index)-", 1)
            spin(0.05)
        }
        spin(0.5)
        expectBottom(scroll, "streaming past an expanded row stays followed")
        expect(feed.eager < 30, "the expanded row has left the tail, tail is \(feed.eager) rows")
        shownOpen["X198"] = nil
        while shownOpen["X198"] == nil, offset(scroll) > 0 { move(scroll, to: max(offset(scroll) - 300, 0)) }
        expect(shownOpen["X198"] != false, "a row that moved from the tail to the lazy stack stays expanded")

        feed.transcript = "Y"
        feed.rows = rows("Y", 100)
        spin(0.6)
        let streaming = feed.rows.count - 1
        let appearsBefore = appears[feed.rows[streaming].id, default: 0]
        for growth in 1...30 {
            feed.rows[streaming] = Row(id: feed.rows[streaming].id, lines: growth)
            spin(0.03)
        }
        spin(0.4)
        expectBottom(scroll, "a row still streaming in the tail stays followed")
        feed.rows += rows("Yn", 1)
        spin(0.4)
        expectBottom(scroll, "a new row under one that finished streaming stays followed")
        expect(appears[feed.rows[streaming].id, default: 0] == appearsBefore, "a row on screen does not move between stacks while it streams")

        feed.transcript = "Z"
        feed.rows = rows("Z", 100)
        spin(0.6)
        NotificationCenter.default.post(name: .toggleRow, object: "Z98")
        spin(0.5)
        let heldOffset = offset(scroll)
        let heldGap = gap(scroll)
        expect(!feed.following, "expanding a tail row holds the place")
        for page in 0..<6 {
            feed.rows = rows("Zo\(page)-", 20) + feed.rows
            spin(0.8)
            expect(abs(gap(scroll) - heldGap) < 5, "older pages keep a place held in the tail and the drift does not build up, after page \(page) distance from bottom \(heldGap) became \(gap(scroll)), offset \(heldOffset) became \(offset(scroll))")
        }

        feed.transcript = "Zd"
        feed.rows = rows("Zd", 100)
        spin(0.6)
        NotificationCenter.default.post(name: .toggleRow, object: "Zd98")
        spin(0.5)
        let busyGap = gap(scroll)
        expect(!feed.following, "expanding a tail row holds the place before a busy page")
        for page in 0..<4 {
            let content = scroll.documentView?.frame.height ?? 0
            if page == 1 { stallAfterGrowth = (content, 2.5) }
            feed.rows = rows("Zdo\(page)-", 20) + feed.rows
            awaitReport("older page \(page) on a busy main thread") { $0.content > content }
            expectEventually(abs(gap(scroll) - busyGap) < 5, "older pages keep a place held in the tail when the main thread is busy as one lands, after page \(page) distance from bottom \(busyGap) became \(gap(scroll))")
            settle(0.8)
            expect(abs(gap(scroll) - busyGap) < 5, "a place held in the tail stays put once a page that landed on a busy main thread settles, after page \(page) distance from bottom \(busyGap) became \(gap(scroll))")
        }

        for start in [0, 300] as [CGFloat] {
            feed.transcript = "Zt\(Int(start))"
            feed.rows = rows("Zt", 100)
            spin(0.6)
            move(scroll, to: start)
            let place = gap(scroll)
            for page in 0..<6 {
                let content = scroll.documentView?.frame.height ?? 0
                feed.rows = rows("Zt\(Int(start))p\(page)-", 20) + feed.rows
                awaitReport("the older page") { $0.content > content }
                expectEventually(abs(gap(scroll) - place) < 2, "older pages loaded in a row keep a reader near the top in place, from \(Int(start)) after page \(page) distance from bottom \(place) became \(gap(scroll))")
                settle(0.3)
                expect(abs(gap(scroll) - place) < 2, "a reader near the top stays in place once page \(page) settles, from \(Int(start)) distance from bottom \(place) became \(gap(scroll))")
            }
        }

        feed.transcript = "Zf"
        feed.rows = rows("Zf", 100)
        spin(0.6)
        move(scroll, to: 300)
        let beforeStream = scroll.documentView?.frame.height ?? 0
        feed.rows = rows("Zfo", 20) + feed.rows
        awaitReport("the older page before a stream") { $0.content > beforeStream }
        settle(0.3)
        var streamedPlace: CGFloat = 0
        for index in 0..<40 {
            feed.rows += rows("Zfs\(index)-", 1)
            spin(0.1)
            if index == 29 { streamedPlace = offset(scroll) }
        }
        expect(!feed.following && offset(scroll) == streamedPlace, "rows streaming below a place held from the end do not carry the reader once the page has settled, offset \(streamedPlace) became \(offset(scroll))")

        for (start, older) in [(0, 1), (0, 40), (300, 1), (300, 40)] as [(CGFloat, Int)] {
            feed.transcript = "Zg\(Int(start))-\(older)"
            feed.rows = rows("Zg", 100)
            spin(0.6)
            move(scroll, to: start)
            spin(0.3)
            let placeRow = readerRow(scroll, feed)
            let placeY = screenY(placeRow, scroll)
            let content = scroll.documentView?.frame.height ?? 0
            readerTops.holdOlderPlace()
            let landed = pageFrames(scroll)
            feed.rows = (0..<20).map { Row(id: "Zg\(Int(start))-\(older)o\($0)", lines: older) } + feed.rows
            awaitReport("an older page of \(older)-line rows") { $0.content > content }
            expectEventually(abs(screenY(placeRow, scroll) - placeY) < 2, "an older page of \(older)-line rows keeps the reader's row in place while rows below it are still estimated, from \(start) \(placeRow) at \(placeY) moved to \(screenY(placeRow, scroll))")
            settle(0.3)
            expect(abs(screenY(placeRow, scroll) - placeY) < 2, "the reader's row stays in place once an older page of \(older)-line rows settles, from \(start) \(placeRow) at \(placeY) moved to \(screenY(placeRow, scroll))")
            expect(landed() == 0, "no frame shows an older page of \(older)-line rows from \(start) at the reader's old offset")
            expect(!feed.following, "holding the reader's row does not start following")
        }

        for older in [1, 40] {
            feed.transcript = "Zb\(older)"
            feed.rows = rows("Zb", 100)
            spin(0.6)
            move(scroll, to: 300)
            spin(0.3)
            let placeRow = readerRow(scroll, feed)
            let placeY = screenY(placeRow, scroll)
            let content = scroll.documentView?.frame.height ?? 0
            readerTops.holdOlderPlace()
            stallAfterGrowth = (content, 2.5)
            let landed = pageFrames(scroll)
            feed.rows = (0..<20).map { Row(id: "Zb\(older)o\($0)", lines: older) } + feed.rows
            awaitReport("an older page of \(older)-line rows on a busy main thread") { $0.content > content }
            expectEventually(abs(screenY(placeRow, scroll) - placeY) < 2, "an older page of \(older)-line rows keeps the reader's row in place when the main thread is busy as it lands, \(placeRow) at \(placeY) moved to \(screenY(placeRow, scroll))")
            settle(0.3)
            expect(abs(screenY(placeRow, scroll) - placeY) < 2, "the reader's row stays in place once a page that landed on a busy main thread settles, \(placeRow) at \(placeY) moved to \(screenY(placeRow, scroll))")
            expect(landed() == 0, "no frame shows an older page of \(older)-line rows that landed on a busy main thread at the reader's old offset")
        }

        feed.transcript = "Zr"
        feed.rows = rows("Zr", 100)
        spin(0.6)
        move(scroll, to: 0)
        spin(0.3)
        let keptY = screenY("Zr1", scroll)
        readerTops.holdOlderPlace()
        let first = feed.rows[0]
        feed.merged = [first.id]
        let mergedFrom = scroll.documentView?.frame.height ?? 0
        feed.rows = rows("Zro", 20) + [Row(id: "Zr0merged", lines: first.lines + 3)] + feed.rows.dropFirst()
        awaitReport("the merged page") { $0.content > mergedFrom }
        expectEventually(abs(screenY("Zr1", scroll) - keptY) < 2, "an older page that merges into the first row keeps the reader in place, Zr1 at \(keptY) moved to \(screenY("Zr1", scroll))")
        settle(0.3)
        expect(abs(screenY("Zr1", scroll) - keptY) < 2, "the reader stays in place once a page that merged into the first row settles, Zr1 at \(keptY) moved to \(screenY("Zr1", scroll))")
        feed.merged = []

        feed.transcript = "Zu"
        feed.rows = [Row(id: "Zu0", lines: 120)]
        spin(0.6)
        move(scroll, to: 600)
        spin(0.3)
        let onlyGap = gap(scroll)
        readerTops.holdOlderPlace()
        feed.merged = ["Zu0"]
        feed.rows = rows("Zuo", 20) + [Row(id: "Zu0merged", lines: 130)]
        settle(0.8)
        expect(abs(gap(scroll) - onlyGap) < 5, "an older page that merges into the only laid-out row keeps the reader's distance from the end, \(onlyGap) became \(gap(scroll))")
        expect(!feed.following, "holding the place in a merged only row does not start following")
        feed.merged = []

        feed.transcript = "Zw"
        feed.rows = [Row(id: "Zw0", lines: 60)] + rows("Zwr", 100)
        spin(0.6)
        move(scroll, to: 0)
        spin(0.6)
        move(scroll, to: 300)
        spin(0.3)
        let lone = feed.rows.filter { live.contains($0.id) && (rowTops[$0.id] ?? .infinity) < offset(scroll) + scroll.contentView.bounds.height }.map(\.id)
        expect(lone == ["Zw0"], "only the first block starts in the visible area before the request, \(lone)")
        readerTops.holdOlderPlace()
        var dragTo = offset(scroll)
        let seen = scroll.contentView.bounds.height
        while !(readerRow(scroll, feed).hasPrefix("Zwr") && screenY(readerRow(scroll, feed), scroll) < seen / 2), dragTo < 80000 {
            dragTo += 400
            drag(scroll, to: dragTo)
        }
        spin(0.3)
        let movedRow = readerRow(scroll, feed)
        let movedY = screenY(movedRow, scroll)
        expect(movedRow.hasPrefix("Zwr") && movedY < seen / 2, "the reader scrolled onto holdable rows while the page loads, reader row \(movedRow) at \(movedY)")
        feed.rows = (0..<20).map { Row(id: "Zwo\($0)", lines: 40) } + feed.rows
        expectEventually(abs(screenY(movedRow, scroll) - movedY) < 2, "a reader who scrolls off a lone first block while a page loads is held where they stop, \(movedRow) at \(movedY) moved to \(screenY(movedRow, scroll))")
        settle(0.3)
        expect(abs(screenY(movedRow, scroll) - movedY) < 2, "the reader stays where they stopped once that page settles, \(movedRow) at \(movedY) moved to \(screenY(movedRow, scroll))")
        expect(!feed.following, "holding the place after a scroll during a load does not start following")

        feed.transcript = "Zs"
        feed.rows = rows("Zs", 5)
        spin(0.5)
        for page in 0..<6 {
            feed.rows = rows("Zs\(page)-", 20) + feed.rows
            spin(0.8)
            expectBottom(scroll, "a short transcript that is all tail stays at the live edge as older pages load, after page \(page)")
        }
        expect(feed.following, "a short transcript filling with older pages keeps following")

        feed.transcript = "Zc"
        feed.rows = rows("Zc", 100)
        spin(0.6)
        expectBottom(scroll, "a transcript opened before expanding a row starts at the live edge")
        NotificationCenter.default.post(name: .toggleRow, object: "Zc98")
        spin(0.5)
        NotificationCenter.default.post(name: .collapseRow, object: "Zc98")
        spin(1.0)
        let revealedTop = rowTops["Zc98"] ?? -1
        expect(revealedTop >= offset(scroll) && revealedTop < scroll.contentView.bounds.maxY && gap(scroll) >= -2, "collapsing a tail row keeps its top on screen and the view inside the content, offset \(offset(scroll)) row top \(revealedTop) gap \(gap(scroll))")

        feed.transcript = "Zh"
        feed.rows = rows("Zc", 100)
        spin(0.6)
        expectBottom(scroll, "a transcript opened before holding an older page's place starts at the live edge")
        NotificationCenter.default.post(name: .toggleRow, object: "Zc98")
        spin(0.5)
        feed.rows = rows("Zh", 20) + feed.rows
        spin(0.3)
        NotificationCenter.default.post(name: .collapseRow, object: "Zc98")
        spin(1.0)
        let heldReveal = rowTops["Zc98"] ?? -1
        expect(heldReveal >= offset(scroll) && heldReveal < scroll.contentView.bounds.maxY, "collapsing a row while an older page's place is held keeps the row's top on screen, offset \(offset(scroll)) row top \(heldReveal)")

        feed.transcript = "F"
        feed.rows = rows("F", 1_500)
        spin(0.6)
        readerScroll(scroll, to: 0)
        feed.rows += rows("Fn", 5)
        spin(0.3)
        expect(!feed.following, "a reader at the top of a long transcript is not following")
        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(1.2)
        expectBottom(scroll, "jump to latest from far up reaches the bottom of the tail")
        expect(feed.following, "jump to latest from far up resumes following")

        feed.transcript = "W"
        feed.rows = rows("W", 100) + [Row(id: "Wtall", lines: 400)]
        spin(0.8)
        expectBottom(scroll, "a transcript opens at the end of a tall newest row")
        feed.rows[feed.rows.count - 1] = Row(id: "Wtall", lines: 600)
        spin(0.6)
        expectBottom(scroll, "a tall newest row that grows stays followed")
        expect(feed.following, "a tall newest row keeps following")

        feed.usesTail = false
        feed.header = 80
        feed.transcript = "H"
        feed.rows = rows("H", 60)
        spin(0.6)
        expectBottom(scroll, "a transcript under a tall header opens at the live edge")
        let bottom = offset(scroll)
        readerScroll(scroll, to: bottom - 400)
        expect(!feed.following, "scrolling up under a tall header stops following; \(geometry(scroll))")
        readerScroll(scroll, to: bottom)
        expect(feed.following, "scrolling back to the end under a tall header follows again, \(Int(gap(scroll))) points short of the bottom")
        for index in 0..<10 {
            feed.rows += rows("Hs\(index)-", 1)
            spin(0.1)
        }
        expectBottom(scroll, "rows streamed under a tall header stay followed")

        feed.header = 44
        for input in ReaderInput.allCases {
            feed.transcript = "S\(input)"
            feed.rows = rows("S\(input)", 60)
            spin(0.6)
            for index in 0..<10 {
                feed.rows += rows("Sa\(input)\(index)-", 1)
                spin(0.05)
            }
            let start = offset(scroll)
            readerInput(scroll, input)
            let readerPlace = restingOffset(scroll)
            expect(start - readerPlace > 100, "a reader's \(input) moved them up while rows stream, from \(start) to \(readerPlace); \(wheelRoute)")
            for index in 0..<20 {
                feed.rows += rows("Sb\(input)\(index)-", 1)
                spin(0.05)
            }
            spin(0.6)
            expect(!feed.following && abs(offset(scroll) - readerPlace) < 1, "a reader who scrolls up with \(input) while rows stream stays put, offset \(readerPlace) became \(offset(scroll))")
        }

        feed.transcript = "P"
        feed.rows = rows("P", 60)
        spin(0.6)
        expect(feed.following, "a fresh transcript follows before a press on its scroller")
        readerInput(scroll, .press)
        for index in 0..<5 {
            feed.rows += rows("Pa\(index)-", 1)
            spin(0.1)
        }
        spin(0.4)
        expect(feed.following && abs(gap(scroll)) < 2, "a press on the scroller that moves nothing keeps following, \(Int(gap(scroll))) pt short; \(geometry(scroll))")

        feed.transcript = "T"
        feed.rows = rows("T", 60)
        spin(0.6)
        feed.leftAt = nil
        var streamed = 0
        let stream = Timer.scheduledTimer(withTimeInterval: 0.02, repeats: true) { _ in
            MainActor.assumeIsolated {
                feed.rows += rows("Tn\(streamed)-", 1)
                streamed += 1
            }
        }
        readerInput(scroll, .nudge)
        stream.invalidate()
        let nudged = offset(scroll)
        // Rows keep the view at the end until the first step lands, so the steps are measured from where the reader left it.
        let nudgeStart = feed.leftAt ?? 0
        expect(streamed > 3, "rows streamed while the reader stepped up, \(streamed)")
        expect(nudgeStart - nudged > 10, "a reader's small steps moved them up, from \(nudgeStart) to \(nudged)")
        for index in 0..<10 {
            feed.rows += rows("Ta\(index)-", 1)
            spin(0.05)
        }
        spin(0.6)
        expect(!feed.following && abs(offset(scroll) - nudged) < 1, "a reader who scrolls up in steps under the reach stays put as rows stream, offset \(nudged) became \(offset(scroll))")

        // Inside a main-queue block the main queue cannot run another, as on a machine too busy to drain it between passes.
        feed.transcript = "Q"
        feed.rows = rows("Q", 60)
        spin(0.6)
        var busyPlace: CGFloat = 0
        var busyDone = false
        DispatchQueue.main.async {
            for index in 0..<5 {
                feed.rows += rows("Qa\(index)-", 1)
                spin(0.05)
            }
            let start = offset(scroll)
            readerInput(scroll, .wheel)
            busyPlace = offset(scroll)
            expect(start - busyPlace > 300, "the reader scrolled up from \(start) to \(busyPlace) while the main queue was busy")
            for index in 0..<10 {
                feed.rows += rows("Qb\(index)-", 1)
                spin(0.05)
            }
            busyDone = true
        }
        while !busyDone { spin(0.05) }
        spin(0.6)
        expect(!feed.following && abs(offset(scroll) - busyPlace) < 1, "a reader who scrolls up while rows stream stays put when the main queue is busy, offset \(busyPlace) became \(offset(scroll)), following \(feed.following)")

        feed.transcript = "N"
        feed.rows = rows("N", 60)
        spin(0.6)
        expectBottom(scroll, "a fresh transcript before a short scroll up opens at the live edge")
        drag(scroll, to: offset(scroll) - 40)
        let nearPlace = offset(scroll)
        expect(!feed.following, "a reader who scrolls to just short of the end stops following")
        for index in 0..<10 { feed.rows += rows("Ns\(index)-", 1); spin(0.05) }
        spin(0.6)
        expect(!feed.following && abs(offset(scroll) - nearPlace) < 1, "a reader who stops just short of the end keeps that place as rows stream, offset \(nearPlace) became \(offset(scroll))")
        drag(scroll, to: bottomOffset(scroll))
        expect(feed.following, "a reader who scrolls back to the end follows again, \(Int(gap(scroll))) points short")

        for top in [0, 44, 69, 70, 100, 120] as [CGFloat] {
            for bottom in [0, 20] as [CGFloat] {
                let size = "header \(Int(top)), bottom inset \(Int(bottom))"
                feed.header = top
                feed.inset = bottom
                feed.transcript = "I\(Int(top))-\(Int(bottom))"
                feed.rows = rows("I\(Int(top))-\(Int(bottom))-", 60)
                spin(0.6)
                expectBottom(scroll, "with \(size) a transcript opens at the live edge")
                let end = offset(scroll)
                readerScroll(scroll, to: end - 400)
                expect(!feed.following, "with \(size) scrolling up stops following; \(geometry(scroll))")
                readerScroll(scroll, to: end)
                expect(feed.following, "with \(size) the exact end follows again, \(Int(gap(scroll))) points short")
                move(scroll, to: end - TranscriptFollow<String>.bottomSlack + 1, held: false)
                expect(feed.following, "with \(size) a layout move inside the slack keeps following")
                expectBottom(scroll, "with \(size) a followed transcript moved inside the slack returns to the end")
                // SwiftUI undoes a clip move made before it finishes its own scroll.
                spin(0.3)
                move(scroll, to: end - TranscriptFollow<String>.bottomSlack - 1)
                expect(!feed.following, "with \(size) a place just past the slack does not follow, \(Int(gap(scroll))) points short; \(geometry(scroll))")
            }
        }
        feed.header = 44
        feed.inset = 100
    }

    @MainActor
    private static func scrollView(in view: NSView) -> NSScrollView? {
        if let scroll = view as? NSScrollView { return scroll }
        return view.subviews.lazy.compactMap { scrollView(in: $0) }.first
    }

    @MainActor
    private static func jumpLandsOnNewest(_ scroll: NSScrollView, _ feed: Feed, _ message: String) {
        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(1.0)
        expectBottom(scroll, message)
        guard let newest = feed.rows.last?.id, let top = rowTops[newest] else { return expect(false, "\(message): the newest row was laid out") }
        let clip = scroll.contentView.bounds
        expect(top >= clip.minY && top < clip.maxY, "\(message): the newest row is in view, top \(Int(top)) in \(Int(clip.minY))..<\(Int(clip.maxY))")
    }

    @MainActor
    private static func nearTheEnd(_ scroll: NSScrollView, _ feed: Feed) {
        let height = scroll.contentView.bounds.height
        spin(0.6)
        for _ in 0..<5 where feed.following {
            let end = (scroll.documentView?.frame.height ?? 0) + scroll.contentView.contentInsets.bottom - height
            move(scroll, to: max(end - height, 0))
            spin(0.4)
        }
        expect(!feed.following, "a reader one screen above the end is not following, \(geometry(scroll))")
        func shown() -> [String] {
            feed.rows.filter { live.contains($0.id) && (rowTops[$0.id] ?? -1) >= offset(scroll) && (rowTops[$0.id] ?? .infinity) < offset(scroll) + height - 60 }.map(\.id)
        }
        for _ in 0..<10 where shown().count < 2 { spin(0.2) }
        let inView = shown()
        guard let anchor = inView.first, let opened = inView.dropFirst().first else {
            let near = feed.rows.compactMap { row in rowTops[row.id].map { (row.id, Int($0), live.contains(row.id)) } }.filter { abs(CGFloat($0.1) - offset(scroll)) < 1500 }
            let place = offset(scroll)
            move(scroll, to: place + 1)
            move(scroll, to: place)
            spin(0.5)
            let nudged = shown()
            return expect(false, "rows are in view one screen above the end, \(geometry(scroll)), live \(live.count), tops near \(near), after a 1 pt nudge \(nudged)")
        }
        NotificationCenter.default.post(name: .toggleRow, object: opened)
        spin(0.4)
        expect(shownOpen[opened] == true, "a row in view expands before the stream")
        let placed = (rowTops[anchor] ?? 0) - offset(scroll)
        feed.crossed = 0
        for index in 0..<60 {
            feed.rows += rows("Tn\(index)-", 1)
            spin(0.05)
        }
        spin(0.5)
        expect(feed.crossed > 0, "rows out of view moved into the lazy stack while away")
        expect(abs((rowTops[anchor] ?? 0) - offset(scroll) - placed) < 1, "a row in view keeps its place when it moves to the lazy stack, moved \(Int((rowTops[anchor] ?? 0) - offset(scroll) - placed))")
        expect(shownOpen[opened] == true, "an expanded row stays expanded after it moves to the lazy stack")
        expect(feed.eager <= TranscriptTail.rows + TranscriptTail.slack, "near the end, 60 rows keep the eager tail bounded, got \(feed.eager)")

        let step: CGFloat = 40
        var jumps: [String] = []
        while gap(scroll) > step {
            let before = offset(scroll)
            let document = scroll.documentView?.frame.height ?? 0
            let tracked = feed.rows.first { (rowTops[$0.id] ?? -1) > before + step && (rowTops[$0.id] ?? .infinity) < before + height }?.id
            let seen = tracked.flatMap { rowTops[$0] }.map { $0 - before }
            move(scroll, to: before + step, held: false)
            if let tracked, let seen, let now = rowTops[tracked] {
                let shift = now - offset(scroll) - (seen - step)
                if abs(shift) > 1 { jumps.append("\(tracked) shifted \(Int(shift)) at offset \(Int(before))->\(Int(offset(scroll))), document \(Int(document))->\(Int(scroll.documentView?.frame.height ?? 0))") }
            }
        }
        expect(jumps.isEmpty, "scrolling down by hand through rows that streamed in while away never jumps: \(jumps)")
        let clip = scroll.contentView
        move(scroll, to: (scroll.documentView?.frame.height ?? 0) + clip.contentInsets.bottom - clip.bounds.height)
        expectBottom(scroll, "the newest row is reachable by hand")
        NotificationCenter.default.post(name: .collapseRow, object: opened)
        spin(0.3)
    }

    @MainActor
    private static func returnMidStream(_ scroll: NSScrollView, _ feed: Feed) {
        move(scroll, to: max(offset(scroll) - 3 * scroll.contentView.bounds.height, 0))
        for index in 0..<20 {
            feed.rows += rows("Tm\(index)-", 1)
            spin(0.05)
        }
        jumpLandsOnNewest(scroll, feed, "jump to latest mid-stream")
        for index in 0..<30 {
            feed.rows += rows("Tq\(index)-", 1)
            spin(0.05)
        }
        spin(0.5)
        expectBottom(scroll, "streaming on after returning stays followed")
        expect(feed.following, "following resumes after jump to latest")
        expect(feed.eager < 30, "after returning, the tail is the end's rows, eager \(feed.eager)")
    }

    // Scrolling through a long transcript builds rows unevenly, so rows above the reader are measured again when the stream grows.
    @MainActor
    private static func readerRowStays(_ scroll: NSScrollView, _ feed: Feed) {
        func place(_ id: String) -> CGFloat { readerTops.top(id).map { $0 - offset(scroll) } ?? .infinity }
        func inView() -> [String] {
            feed.rows.filter { (0..<600).contains(place($0.id)) }.map(\.id)
        }
        feed.transcript = "Ra"
        feed.rows = rows("Ra", 400)
        spin(0.6)
        move(scroll, to: 0)
        while gap(scroll) > 2500 { readerScroll(scroll, to: offset(scroll) + 2000) }
        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(1.0)
        readerScroll(scroll, to: offset(scroll) - 150)
        expect(!feed.following, "a reader just above the end of a long transcript is not following")
        waitUntil { !inView().isEmpty }
        guard let anchor = inView().first else { return expect(false, "a row is in view above the end, \(geometry(scroll))") }
        let placed = place(anchor)
        let contentTop = readerTops.top(anchor) ?? 0
        var worst: CGFloat = 0
        var shifted: CGFloat = 0
        guard let anchorIndex = feed.rows.firstIndex(where: { $0.id == anchor }),
              let above = feed.rows[..<anchorIndex].lastIndex(where: { readerTops.top($0.id) != nil })
        else { return expect(false, "a laid-out row sits above the reader's row, \(geometry(scroll))") }
        // Ordered after Core Animation's commit, so each sample is a frame the reader is shown.
        var frames = 0
        let shown = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, true, 2_000_001) { _, _ in
            MainActor.assumeIsolated {
                frames += 1
                worst = max(worst, abs(place(anchor) - placed))
            }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), shown, .commonModes)
        var unseen: [Int] = []
        for index in 0..<40 {
            let framesBefore = frames
            feed.rows += rows("Rs\(index)-", 1)
            if index % 8 == 0 { feed.rows[above] = Row(id: feed.rows[above].id, lines: feed.rows[above].lines + 1) }
            spin(0.05)
            waitUntil { frames > framesBefore }
            if frames == framesBefore { unseen.append(index) }
            worst = max(worst, abs(place(anchor) - placed))
            shifted = max(shifted, abs((readerTops.top(anchor) ?? contentTop) - contentTop))
        }
        CFRunLoopRemoveObserver(CFRunLoopGetMain(), shown, .commonModes)
        expect(unseen.isEmpty, "each update reached a frame the reader is shown, none after updates \(unseen)")
        spin(0.4)
        expect(shifted >= 10, "a row above the reader that grows while the stream runs moves the reader's row in the content, so there is something to hold, moved \(shifted)")
        expect(abs(place(anchor) - placed) < 1 && worst < 2, "the reader's row stays put while the stream grows below it and a row above it grows, \(anchor) at \(placed) moved to \(place(anchor)), at most \(worst)")
        expect(!feed.following, "a reader above the end keeps not following while rows stream")

        waitUntil { inView().count >= 2 }
        guard let crossing = inView().first(where: { shownOpen[$0] != true }), let crossingTop = readerTops.top(crossing),
              let index = feed.rows.firstIndex(where: { $0.id == crossing }), index + 1 < feed.rows.count
        else { return expect(false, "two short rows are in view above the end, \(inView()) \(geometry(scroll))") }
        let next = feed.rows[index + 1].id
        readerScroll(scroll, to: crossingTop + 10)
        waitUntil { place(next).isFinite }
        let readerAt = place(next)
        let grown = feed.rows.firstIndex { $0.id == crossing }!
        feed.rows[grown] = Row(id: crossing, lines: feed.rows[grown].lines + 8)
        spin(0.6)
        expect(abs(place(next) - readerAt) < 1, "a row across the top of the view that grows leaves the reader's row below it in place, \(next) at \(readerAt) moved to \(place(next))")


        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(1.0)
        for index in 0..<20 {
            feed.rows += rows("Rf\(index)-", 1 + index % 5)
            spin(0.05)
        }
        spin(0.5)
        expectBottom(scroll, "a following reader stays at the end of a long transcript while rows above are measured again")
        expect(feed.following, "a following reader keeps following")
    }

    // Rows of very different heights leave the lazy stack's estimate of the rows it has not built far off, and it redoes that estimate whenever a row joins the eager tail.
    @MainActor
    private static func approachTheEnd(_ scroll: NSScrollView, _ feed: Feed) {
        feed.covers = true
        defer { feed.covers = false }
        feed.transcript = "Ap"
        feed.rows = (0..<300).map { Row(id: "Ap\($0)", lines: $0 % 5 == 0 && $0 < 280 ? 60 : 1) }
        spin(0.6)
        move(scroll, to: 0)
        move(scroll, to: bottomOffset(scroll) - 12000)
        expect(!feed.following, "a reader well above the end of a long transcript is not following")
        let flips = feed.flips
        let height = scroll.contentView.bounds.height
        var gestures = 0
        while gap(scroll) > 1, gestures < 150 {
            gestures += 1
            let top = offset(scroll)
            guard let reference = feed.rows.compactMap({ row in readerTops.top(row.id).map { (row.id, $0) } }).filter({ $0.1 < top + height }).max(by: { $0.1 < $1.1 }) else {
                return expect(false, "a row is laid out in view on the way to the end, \(geometry(scroll))")
            }
            let before = reference.1 - top
            let sent = wheelGesture(scroll, by: 400)
            guard let after = readerTops.top(reference.0).map({ $0 - offset(scroll) }) else {
                return expect(false, "the reader's row \(reference.0) is still laid out after a \(Int(sent)) pt scroll, gesture \(gestures)")
            }
            expect(abs(after - (before - sent)) < 2, "the reader's row moves with their scroll on the way to the end: \(reference.0) at \(Int(before)) moved to \(Int(after)) for a \(Int(sent)) pt scroll, gesture \(gestures), following flipped \(feed.flips - flips) times")
            if gap(scroll) > TranscriptFollow<String>.readerReach {
                expect(feed.flips == flips, "following stays off until the reader reaches the end, flipped \(feed.flips - flips) times by gesture \(gestures) with \(Int(gap(scroll))) pt left; \(geometry(scroll))")
            }
        }
        expect(gestures > 10, "the approach took many gestures, \(gestures)")
        spin(1.5)
        expect(feed.following && abs(gap(scroll)) < 2, "a reader who scrolls to the end of a mixed transcript is following there, after \(gestures) gestures; \(geometry(scroll))")
        expect(feed.flips - flips == 1, "following turned on once, at the end, flipped \(feed.flips - flips) times over \(gestures) gestures")

        // A reply streaming into the last row, and a table in it settling taller, must not leave the end out of view even for a frame.
        var worst: CGFloat = 0
        func grow(_ lines: Int) {
            let last = feed.rows.count - 1
            let id = feed.rows[last].id
            let before = rowHeights[id]
            feed.rows[last] = Row(id: id, lines: feed.rows[last].lines + lines)
            // The lazy stack can re-estimate unbuilt rows in the same layout by as much as the row grew, so only the row's own height shows the growth was laid out.
            func laidOut() -> Bool {
                guard let height = rowHeights[id], let before, height > before, let content = reported?.content else { return false }
                return scroll.documentView?.frame.height == content
            }
            waitUntil(laidOut)
            expect(laidOut(), "the last row's growth was laid out and reached the document, \(id) \(String(describing: before)) became \(String(describing: rowHeights[id])), document \(scroll.documentView?.frame.height ?? 0) reported \(String(describing: reported?.content))")
            spin(0.016)
        }
        for growth in 0..<30 {
            grow(growth % 5 == 4 ? 20 : 3)
            worst = max(worst, gap(scroll))
        }
        spin(0.4)
        expect(worst < 2 && feed.following && abs(gap(scroll)) < 2, "a following reader stays at the end while the last row grows, at most \(Int(worst)) pt short a frame after each growth; \(geometry(scroll))")

        readerScroll(scroll, to: offset(scroll) - 40)
        spin(0.4)
        expect(!feed.following, "a reader who scrolls 40 pt up from the end stops following")
        func readerRow() -> (id: String, screen: CGFloat)? {
            let top = offset(scroll)
            return feed.rows.compactMap { row in readerTops.top(row.id).map { (row.id, $0 - top) } }.filter { $0.1 < scroll.contentView.bounds.height }.max { $0.1 < $1.1 }
        }
        func place(_ id: String) -> CGFloat { readerTops.top(id).map { $0 - offset(scroll) } ?? .infinity }
        guard let nudged = readerRow() else { return expect(false, "a row is laid out in view after scrolling up from the end, \(geometry(scroll))") }
        for _ in 0..<5 { grow(3) }
        spin(0.4)
        expect(!feed.following && abs(place(nudged.id) - nudged.screen) < 1, "a reader who scrolled up from a pinned end keeps their place as the last row grows, \(nudged.id) at \(Int(nudged.screen)) moved to \(place(nudged.id))")

        NotificationCenter.default.post(name: .jumpToLatest, object: nil)
        spin(1.0)
        expectBottom(scroll, "jump to latest returns to the end of the mixed transcript")
        expect(feed.following, "jump to latest follows again")
        scroll.pageUp(nil)
        spin(1.0)
        expect(!feed.following && gap(scroll) > 100, "a reader who pages up from the end stops following, gap \(Int(gap(scroll)))")
        guard let paged = readerRow() else { return expect(false, "a row is laid out in view after paging up, \(geometry(scroll))") }
        for _ in 0..<5 { grow(3) }
        spin(0.4)
        expect(!feed.following && abs(place(paged.id) - paged.screen) < 1, "a reader who paged up from the end keeps their place as the last row grows, \(paged.id) at \(Int(paged.screen)) moved to \(place(paged.id))")
    }

    enum ReaderInput: CaseIterable {
        case wheel, pageUp, scroller
        static var allCases: [ReaderInput] { [.wheel, .pageUp, .scroller] }
        case press, nudge
    }

    @MainActor
    private static func clip(in view: NSView) -> TranscriptClip? {
        (view as? TranscriptClipAnchor.AnchorView)?.clip ?? view.subviews.lazy.compactMap { clip(in: $0) }.first
    }

    // Sent through the application, where AppKit runs event monitors, and to the handling view only if the hidden window was not routed it.
    // A wheel event built here has no window, so it is handed to the transcript's monitor as AppKit would route it to this window.
    @MainActor
    private static func readerInput(_ scroll: NSScrollView, _ input: ReaderInput) {
        guard let window = scroll.window, let content = window.contentView else { return expect(false, "the transcript is in a window") }
        switch input {
        case .wheel, .nudge:
            let center = scroll.convert(NSPoint(x: scroll.bounds.midX, y: scroll.bounds.midY), to: nil)
            guard let target = content.hitTest(content.convert(center, from: nil)) else { return expect(false, "the transcript is under the pointer") }
            let screen = window.convertPoint(toScreen: center)
            let flipped = (NSScreen.screens.first?.frame.height ?? 0) - screen.y
            let steps: [(Int64, Int32)] = input == .nudge ? [(1, 0)] + Array(repeating: (2, 1), count: 40) + [(4, 0)] : [(1, 0), (2, 400), (4, 0)]
            // A synthetic gesture can reach the scroll view and move nothing, which is no reader's scroll, so a wheel gesture that neither the clip nor any reported geometry saw move is sent again.
            let before = offset(scroll)
            lowestReported = before
            var moved = false
            for attempt in 0..<(input == .wheel ? 3 : 1) where attempt == 0 || !moved {
            for (phase, delta) in steps {
                let event = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: delta, wheel2: 0, wheel3: 0)!
                event.setIntegerValueField(.scrollWheelEventScrollPhase, value: phase)
                event.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
                event.location = CGPoint(x: screen.x, y: flipped)
                let wheel = NSEvent(cgEvent: event)!
                if delta != 0 { wheelRoute = "pointer \(wheel.locationInWindow) for center \(center), \(NSScreen.screens.count) screens, leaves \(clip(in: content)?.movesAway(wheel, in: window) ?? false)" }
                clip(in: content)?.receive(wheel, in: window)
                target.scrollWheel(with: wheel)
                spin(input == .nudge ? 0.03 : 0.016)
                if offset(scroll) != before || lowestReported < before - 0.5 { moved = true }
            }
            }
        case .pageUp:
            window.makeFirstResponder(scroll.verticalScroller)
            let key = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                                       context: nil, characters: "", charactersIgnoringModifiers: "", isARepeat: false, keyCode: 116)!
            let before = offset(scroll)
            NSApp.sendEvent(key)
            if offset(scroll) == before { scroll.pageUp(nil) }
        case .scroller, .press:
            guard let scroller = scroll.verticalScroller else { return expect(false, "the transcript has a scroller") }
            let knob = scroller.rect(for: .knob)
            let grab = scroller.convert(NSPoint(x: knob.midX, y: knob.midY), to: nil)
            let drag = scroller.convert(NSPoint(x: knob.midX, y: knob.midY - (input == .press ? 0 : 40)), to: nil)
            func mouse(_ type: NSEvent.EventType, _ point: NSPoint) -> NSEvent {
                NSEvent.mouseEvent(with: type, location: point, modifierFlags: [], timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: window.windowNumber,
                                   context: nil, eventNumber: 0, clickCount: 1, pressure: 1)!
            }
            NSApp.postEvent(mouse(.leftMouseDragged, drag), atStart: false)
            NSApp.postEvent(mouse(.leftMouseUp, drag), atStart: false)
            let down = mouse(.leftMouseDown, grab)
            let before = offset(scroll)
            NSApp.sendEvent(down)
            if offset(scroll) == before { scroller.mouseDown(with: down) }
        }
        spin(0.4)
    }

    // One phased gesture, measured by how far the offset moved, so a re-estimate the gesture triggers is not corrected away by another.
    @MainActor
    private static func wheelGesture(_ scroll: NSScrollView, by dy: CGFloat) -> CGFloat {
        guard let window = scroll.window, let content = window.contentView else { expect(false, "the transcript is in a window"); return 0 }
        let center = scroll.convert(NSPoint(x: scroll.bounds.midX, y: scroll.bounds.midY), to: nil)
        guard let target = content.hitTest(content.convert(center, from: nil)) else { expect(false, "the transcript is under the pointer"); return 0 }
        func wheel(_ phase: Int64, _ delta: Int32) -> NSEvent {
            let event = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: delta, wheel2: 0, wheel3: 0)!
            event.setIntegerValueField(.scrollWheelEventScrollPhase, value: phase)
            event.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
            return NSEvent(cgEvent: event)!
        }
        let start = offset(scroll)
        target.scrollWheel(with: wheel(1, 0))
        var sent: CGFloat = 0
        while sent < dy {
            let part = min(dy - sent, 400)
            target.scrollWheel(with: wheel(2, -Int32(part)))
            sent += part
            spin(0.016)
        }
        target.scrollWheel(with: wheel(4, 0))
        spin(0.4)
        return offset(scroll) - start
    }

    @MainActor
    private static func heldSelection(_ scroll: NSScrollView, _ feed: Feed) {
        move(scroll, to: offset(scroll) - 150)
        spin(0.4)
        expect(!feed.following, "a reader just above the end is not following")
        let height = scroll.contentView.bounds.height
        guard let anchor = feed.rows.dropFirst(feed.rows.count - feed.eager).first(where: { live.contains($0.id) && (rowTops[$0.id] ?? -1) >= offset(scroll) && (rowTops[$0.id] ?? .infinity) < offset(scroll) + height - 60 })?.id
        else { return expect(false, "an eager row is in view just above the end, eager \(feed.eager) \(geometry(scroll))") }
        NotificationCenter.default.post(name: .toggleRow, object: anchor)
        spin(0.4)
        expect(shownOpen[anchor] == true, "an eager row in view expands")
        let placed = (rowTops[anchor] ?? 0) - offset(scroll)
        feed.crossed = 0
        let top = rowTops[anchor] ?? 0
        let selection = SelectedText(frame: NSRect(x: 0, y: top + 1, width: 10, height: 10))
        feed.hold.anchor?.addSubview(selection)
        expect(feed.hold.held(over: [CGRect(x: 0, y: top, width: 600, height: 20)], buttons: 0), "a selection in a row that would move holds the tail")
        expect(!feed.hold.held(over: [CGRect(x: 0, y: top - 400, width: 600, height: 300)], buttons: 0), "a selection outside the rows that would move does not hold the tail")
        for index in 0..<40 {
            feed.rows += rows("Th\(index)-", 1)
            spin(0.05)
        }
        spin(0.3)
        let index = feed.rows.firstIndex { $0.id == anchor } ?? 0
        expect(index >= feed.rows.count - feed.eager, "no row in view crosses stacks while the reader holds a selection or a drag, crossed \(feed.crossed), eager \(feed.eager)")
        expect(abs((rowTops[anchor] ?? 0) - offset(scroll) - placed) < 1, "a held row keeps its place while the stream grows below it")
        expect(feed.eager >= 40, "a held tail keeps streamed rows eager, got \(feed.eager)")
        selection.removeFromSuperview()
        for index in 0..<2 {
            feed.rows += rows("Ti\(index)-", 1)
            spin(0.3)
        }
        expect(feed.crossed >= TranscriptTail.stranded, "once released, the stranded rows in view move into the lazy stack, crossed \(feed.crossed)")
        expect(feed.eager < TranscriptTail.rows + TranscriptTail.slack, "the released tail is bounded, got \(feed.eager)")
        expect(abs((rowTops[anchor] ?? 0) - offset(scroll) - placed) < 1, "a row in view keeps its place when it crosses into the lazy stack, moved \(Int((rowTops[anchor] ?? 0) - offset(scroll) - placed))")
        expect(shownOpen[anchor] == true, "an expanded row stays expanded when it crosses into the lazy stack")
        NotificationCenter.default.post(name: .collapseRow, object: anchor)
        spin(0.3)
        jumpLandsOnNewest(scroll, feed, "jump to latest after a held stream")
    }

    @MainActor
    private static func spin(_ seconds: Double) {
        RunLoop.main.run(until: Date().addingTimeInterval(seconds))
    }

    // A starved main thread can spend the whole wait in one run loop turn, so a settle check also waits out turns for queued restores to run.
    @MainActor
    private static func settle(_ seconds: Double) {
        let deadline = Date().addingTimeInterval(seconds)
        var turns = 0
        while Date() < deadline || turns < 20 {
            spin(0.02)
            turns += 1
        }
    }

    // A bare clip move is not a reader's input, so one the transcript never saw leave the end is pinned back while following; it is made again until it holds.
    @MainActor
    private static func move(_ scroll: NSScrollView, to y: CGFloat, held: Bool = true) {
        for _ in 0..<(held ? 5 : 1) {
            scroll.contentView.scroll(to: NSPoint(x: 0, y: y))
            scroll.reflectScrolledClipView(scroll.contentView)
            let placed = offset(scroll)
            awaitReport("the scroll") { abs($0.offset - offset(scroll)) < 1 }
            spin(0.3)
            if abs(offset(scroll) - placed) < 1 { return }
        }
    }

    // Phased trackpad gestures, which SwiftUI does not undo on a busy main thread as it can a bare clip move; rows built on the way are measured again, so a further gesture covers what is left.
    @MainActor
    private static func readerScroll(_ scroll: NSScrollView, to y: CGFloat) {
        guard let window = scroll.window, let content = window.contentView else { return expect(false, "the transcript is in a window") }
        let center = scroll.convert(NSPoint(x: scroll.bounds.midX, y: scroll.bounds.midY), to: nil)
        guard let target = content.hitTest(content.convert(center, from: nil)) else { return expect(false, "the transcript is under the pointer") }
        func wheel(_ phase: Int64, _ dy: Int32) -> NSEvent {
            let event = CGEvent(scrollWheelEvent2Source: nil, units: .pixel, wheelCount: 1, wheel1: dy, wheel2: 0, wheel3: 0)!
            event.setIntegerValueField(.scrollWheelEventScrollPhase, value: phase)
            event.setIntegerValueField(.scrollWheelEventIsContinuous, value: 1)
            return NSEvent(cgEvent: event)!
        }
        for _ in 0..<5 {
            let left = Int32((offset(scroll) - y).rounded())
            if left == 0 { break }
            target.scrollWheel(with: wheel(1, 0))
            var sent: Int32 = 0
            while sent != left {
                let part = max(min(left - sent, 400), -400)
                target.scrollWheel(with: wheel(2, part))
                sent += part
                spin(0.016)
            }
            target.scrollWheel(with: wheel(4, 0))
            awaitReport("the scroll") { abs($0.offset - offset(scroll)) < 1 }
            spin(0.3)
        }
        expect(abs(offset(scroll) - y) < 1, "the reader's scroll reached \(y), stopped at \(offset(scroll)); \(geometry(scroll))")
    }

    // A loaded machine can take longer than any fixed wait to report a change, so checks start from the reported geometry.
    @MainActor
    private static func awaitReport(_ what: String, _ done: ((offset: CGFloat, content: CGFloat)) -> Bool) {
        waitUntil { reported.map(done) == true }
        expect(reported.map(done) == true, "the transcript reported \(what) within 2 s, last report \(String(describing: reported))")
    }

    // A live scroll, as a trackpad or wheel gesture reports it, so the transcript sees a reader's scroll phases.
    @MainActor
    private static func drag(_ scroll: NSScrollView, to y: CGFloat) {
        NotificationCenter.default.post(name: NSScrollView.willStartLiveScrollNotification, object: scroll)
        spin(0.05)
        scroll.contentView.scroll(to: NSPoint(x: 0, y: y))
        scroll.reflectScrolledClipView(scroll.contentView)
        NotificationCenter.default.post(name: NSScrollView.didLiveScrollNotification, object: scroll)
        awaitReport("the scroll") { abs($0.offset - offset(scroll)) < 1 }
        spin(0.05)
        NotificationCenter.default.post(name: NSScrollView.didEndLiveScrollNotification, object: scroll)
        spin(0.3)
    }

    // Ordered after Core Animation's commit, so each sample is a frame the reader is shown; the stop closure counts frames with the content grown under an unmoved clip.
    @MainActor
    private static func pageFrames(_ scroll: NSScrollView) -> () -> Int {
        let start = offset(scroll)
        let content = scroll.documentView?.frame.height ?? 0
        var stale = 0
        let shown = CFRunLoopObserverCreateWithHandler(nil, CFRunLoopActivity.beforeWaiting.rawValue, true, 2_000_001) { _, _ in
            MainActor.assumeIsolated {
                if (scroll.documentView?.frame.height ?? 0) > content, offset(scroll) == start { stale += 1 }
            }
        }
        CFRunLoopAddObserver(CFRunLoopGetMain(), shown, .commonModes)
        return {
            CFRunLoopRemoveObserver(CFRunLoopGetMain(), shown, .commonModes)
            return stale
        }
    }

    // Keyboard paging animates on after the key is handled, so the reader's place is read once the offset stops moving.
    @MainActor
    private static func restingOffset(_ scroll: NSScrollView) -> CGFloat {
        var last = offset(scroll)
        var still = 0
        let deadline = Date().addingTimeInterval(2)
        while still < 3, Date() < deadline {
            spin(0.05)
            still = offset(scroll) == last ? still + 1 : 0
            last = offset(scroll)
        }
        return last
    }

    @MainActor
    private static func bottomOffset(_ scroll: NSScrollView) -> CGFloat {
        offset(scroll) + gap(scroll)
    }

    @MainActor
    private static func readerRow(_ scroll: NSScrollView, _ feed: Feed) -> String {
        feed.rows.filter { live.contains($0.id) && (rowTops[$0.id] ?? -1) >= offset(scroll) }.min { (rowTops[$0.id] ?? 0) < (rowTops[$1.id] ?? 0) }?.id ?? "none"
    }

    @MainActor
    private static func screenY(_ row: String, _ scroll: NSScrollView) -> CGFloat {
        live.contains(row) ? (rowTops[row] ?? .infinity) - offset(scroll) : .infinity
    }

    @MainActor
    private static func offset(_ scroll: NSScrollView) -> CGFloat {
        scroll.contentView.bounds.origin.y
    }

    @MainActor
    private static func gap(_ scroll: NSScrollView) -> CGFloat {
        let clip = scroll.contentView
        return (scroll.documentView?.frame.height ?? 0) + clip.contentInsets.bottom - clip.bounds.maxY
    }

    @MainActor
    private static func expectBottom(_ scroll: NSScrollView, _ message: String) {
        expectEventually(abs(gap(scroll)) < 2, "\(message), \(Int(gap(scroll))) points short of the bottom at offset \(Int(offset(scroll))); \(geometry(scroll))")
    }

    @MainActor
    private static func geometry(_ scroll: NSScrollView) -> String {
        let clip = scroll.contentView
        let ids = watched?.rows.suffix(2).map(\.id) ?? []
        let pitch = ids.count == 2 ? (rowTops[ids[1]] ?? 0) - (rowTops[ids[0]] ?? 0) : 0
        return "document \(scroll.documentView?.frame.height ?? 0), clip \(clip.bounds), insets top \(clip.contentInsets.top) bottom \(clip.contentInsets.bottom), following \(watched?.following ?? false), last row pitch \(pitch); SwiftUI geometry, newest last at \(String(format: "%.3f", Date().timeIntervalSince1970.truncatingRemainder(dividingBy: 100))):\n  " + seenGeometry.joined(separator: "\n  ")
    }

    @MainActor
    private static func expectEventually(_ condition: @autoclosure () -> Bool, _ message: @autoclosure () -> String) {
        waitUntil(condition)
        expect(condition(), message())
    }

    // A stalled main thread uses up wall time without running anything, so the wait also lasts a second of run loop turns.
    @MainActor
    private static func waitUntil(_ condition: () -> Bool) {
        let deadline = Date().addingTimeInterval(2)
        var turns = 0
        while !condition(), Date() < deadline || turns < 50 {
            spin(0.02)
            turns += 1
        }
    }

    private static func expect(_ condition: Bool, _ message: String) {
        guard condition else {
            print("FAIL: \(message)")
            exit(1)
        }
    }
}
