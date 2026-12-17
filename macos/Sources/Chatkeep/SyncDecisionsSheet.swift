import ChatkeepKit
import SwiftUI

/// `claude sync decide`: what happens to each chat, scheduled task or environment that one
/// account deleted while another account of the profile still lists it. An environment whose
/// accounts hold different versions is compared in its own dialog, opened from here.
struct SyncDecisionsSheet: View {
    let profile: String
    /// Everything of the profile, or only the items of the screen it was opened from.
    let scope: DecideScope
    /// What waits as it was when the sheet opened or last changed before a run, so the rows
    /// stay in place after the decisions are applied.
    @State private var items: [SyncPending.Chat] = []
    @State private var conflicts: [SyncPending.Conflict] = []
    @State private var choices = DeleteChoices()
    /// The environment whose versions show side by side, on top of this sheet.
    @State private var comparing: CompareTarget?
    @State private var flow = WriteFlow<Report>()
    @Environment(AppModel.self) private var app

    init(profile: String, scope: DecideScope = .everything) {
        self.profile = profile
        self.scope = scope
    }

    /// The list scrolls inside a fixed height from this many rows on.
    private static let rowsBeforeScrolling = 6
    private static let listHeight: CGFloat = 330

    static let legend = "Remove: it goes from the other accounts too. Keep: it stays where it still is and you are not asked again. Put back: it returns to the account you deleted it in."

    private var waiting: SyncPending.Profile? { app.accounts.pendingProfile(profile) }

    private func show(_ waiting: SyncPending.Profile?) {
        items = (waiting?.chats ?? []).filter(scope.shows)
        conflicts = (waiting?.conflicts ?? []).filter(scope.shows)
    }

    /// Each item with its decision, for what was chosen; after a run, what was carried out.
    private var decided: [(item: SyncPending.Chat, decision: SyncDecision)] {
        items.compactMap { item in choices.decision(for: item).map { (item, $0) } }
    }

    private var command: WriteCommand<Report>? {
        choices.command(profile: profile, items: items)
    }

    private var incompleteReason: String {
        items.isEmpty ? "Nothing waits for a decision here." : scope.nothingChosenReason
    }

    var body: some View {
        WriteSheet(
            title: scope.title(items, conflicts: conflicts, profile: profile),
            summary: "",
            applyLabel: choices.applyLabel(items),
            command: command,
            flow: flow,
            applyingText: DeleteChoices.applyingText(decided.count),
            footer: choices.footer(items),
            incompleteReason: incompleteReason,
            finishedTitle: DeleteChoices.appliedTitle(decided.count),
            showsEditingHint: false,
            retriesOnFailure: true,
            showsActivity: true,
            appliedContent: { AnyView(applied($0)) },
            fields: {
                // With only environments that differ there is nothing deleted to show.
                if !items.isEmpty || conflicts.isEmpty {
                    deletedSection
                }
                if decided.contains(where: { $0.item.isTask && $0.decision == .remove }) {
                    Section {
                        NoticeRow(
                            kind: .decide,
                            title: "A removed task stops running in every account of this profile",
                            text: "Keep leaves it running where it still is."
                        )
                    }
                }
                if !conflicts.isEmpty {
                    conflictsSection
                }
            },
            extra: { _ in EmptyView() }
        )
        .onAppear { show(waiting) }
        .onChange(of: waiting) { _, now in
            if !flow.isBusy, !flow.isFinished { show(now) }
        }
        .onChange(of: flow.isBusy) { _, busy in
            // What changed while a preview ran shows once it is done.
            if !busy, !flow.isFinished { show(waiting) }
        }
        .task {
            // The menu bar opens this sheet before the Accounts page has read the account
            // names, and every row names the accounts it is about. The schedule of a task comes
            // from the list of sync items.
            if !app.accounts.list.hasLoaded { app.accounts.loadAll() }
            if !app.syncItems.items.hasLoaded, !app.syncItems.items.isLoading { app.syncItems.load() }
        }
        .sheet(item: $comparing) { target in
            EnvironmentCompareSheet(profile: target.profile, key: target.key)
                .environment(app)
        }
    }

    // MARK: - Deleted items

    private var deletedSection: some View {
        Section {
            if items.isEmpty {
                Text(app.accounts.pending.hasLoaded ? "Nothing waits for a decision in this profile." : "Reading what waits\u{2026}")
                    .foregroundStyle(.secondary)
            } else {
                ScrollingRows(count: items.count, limit: Self.rowsBeforeScrolling, height: Self.listHeight) {
                    ForEach(Array(items.enumerated()), id: \.element.id) { index, item in
                        if index > 0 { Divider() }
                        row(item)
                    }
                }
            }
        } header: {
            HStack(spacing: 4) {
                Text("What happens to each one")
                HelpTip(text: Self.legend)
                Spacer()
                Menu("Set all to") {
                    Button("Remove") { choices.setAll(.remove, in: items) }
                    Button("Keep") { choices.setAll(.keep, in: items) }
                    Button("Put back") { choices.setAll(.restore, in: items) }
                    Divider()
                    Button("Nothing yet") { choices.setAll(nil, in: items) }
                }
                .pillMenuStyle()
                .controlSize(.small)
                .fixedSize()
                .disabled(items.isEmpty)
                .help(items.isEmpty ? "There is nothing to choose for." : "Choose the same for every row. A row where that has to wait keeps its own choice.")
            }
        }
    }

    private func row(_ item: SyncPending.Chat) -> some View {
        HStack(spacing: 12) {
            Image(systemName: Self.symbol(item.kind ?? .chat))
                .foregroundStyle(.tint)
                .frame(width: 20)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(item.title ?? item.environment?.name ?? "Untitled").lineLimit(1)
                Text(detail(for: item))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                    .lineLimit(2)
                if let note = item.waitNote(openAccount: openAccount(listing: item)) {
                    Text(note)
                        .font(.caption)
                        .foregroundStyle(Theme.warning)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 8)
            DecisionChoice(
                selection: choices.decision(for: item),
                problem: item.problem(for:),
                name: item.title ?? item.noun
            ) { choices.set($0, for: item) }
        }
        .padding(.vertical, 7)
    }

    /// The name of the account the Claude app has open, when it lists this item.
    private func openAccount(listing item: SyncPending.Chat) -> String? {
        guard let open = app.accounts.list.value?.app?.open, item.listedIn.contains(open) else { return nil }
        return app.accounts.label(for: open)
    }

    /// Where it was deleted and where it is still listed, two accounts by name and the rest
    /// counted; for a task when it runs, for an environment what it holds.
    private func detail(for item: SyncPending.Chat) -> String {
        let names = app.accounts.shortLabels(for:)
        var parts = ["Deleted in \(names(item.deletedIn))", "still listed in \(names(item.listedIn))"]
        if item.isTask, let task = app.syncItems.profiles.first(where: { $0.name == profile })?.items(.tasks).first(where: { $0.key == item.chat }),
           let words = task.schedule?.words() {
            let runs = words == SyncItems.Schedule.custom
                ? "runs on a custom schedule"
                : "runs \(words.prefix(1).lowercased())\(words.dropFirst())"
            parts.append(task.enabled == false ? "\(runs), switched off" : runs)
        }
        if let brief = item.environment?.brief, !brief.isEmpty {
            parts.append(brief)
        }
        return parts.joined(separator: " \u{00B7} ")
    }

    // MARK: - Environments that differ

    private var conflictsSection: some View {
        Section {
            ScrollingRows(count: conflicts.count, limit: Self.rowsBeforeScrolling, height: Self.listHeight) {
                ForEach(Array(conflicts.enumerated()), id: \.element.id) { index, conflict in
                    if index > 0 { Divider() }
                    conflictRow(conflict)
                }
            }
        } header: {
            HStack(spacing: 4) {
                Text("Differs between accounts")
                HelpTip(text: "Same name, different settings in each account. Compare shows the versions side by side: pick the one every account gets, or keep them apart.")
            }
        }
    }

    private func conflictRow(_ conflict: SyncPending.Conflict) -> some View {
        HStack(spacing: 12) {
            Image(systemName: Self.symbol(.environment))
                .foregroundStyle(.tint)
                .frame(width: 20)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                Text(conflict.title).lineLimit(1)
                if let summary = summary(of: conflict) {
                    Text(summary)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(2)
                }
                if conflict.waits {
                    Text("The Claude app is open. Quit it to use one version. \(conflict.keepApartTitle) works now.")
                        .font(.caption)
                        .foregroundStyle(Theme.warning)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            Spacer(minLength: 8)
            Button("Compare\u{2026}") { comparing = CompareTarget(profile: profile, key: conflict.key) }
                .secondaryActionStyle()
                .help("See the versions side by side and pick one")
                .accessibilityLabel("Compare the versions of \(conflict.title)")
        }
        .padding(.vertical, 7)
    }

    /// `Differs in folders and model · Work used it today, Personal 3 weeks ago`.
    /// One version has nothing to differ from: the row says why it waits instead.
    private func summary(of conflict: SyncPending.Conflict) -> String? {
        if conflict.hasOneVersion { return conflict.whyItWaits }
        var parts: [String] = []
        if !conflict.differs.isEmpty { parts.append("Differs in \(conflict.differences)") }
        if let usage = usage(of: conflict) { parts.append(usage) }
        return parts.isEmpty ? nil : parts.joined(separator: " \u{00B7} ")
    }

    /// Who used which version last, the most recent first: `Work used it today, Personal 3
    /// weeks ago`. Nothing when no version was ever used. With many versions, two are named and
    /// the rest counted.
    private func usage(of conflict: SyncPending.Conflict) -> String? {
        guard conflict.versions.contains(where: { $0.environment.lastUsed != nil }) else { return nil }
        let shown = conflict.versions.prefix(NameList.named).enumerated().map { index, version in
            let who = app.accounts.shortLabels(for: version.accounts)
            guard let used = version.environment.lastUsed else {
                return index == 0 ? "\(who) never used it" : "\(who) never"
            }
            return index == 0 ? "\(who) used it \(Format.day(used))" : "\(who) \(Format.day(used))"
        }
        let more = conflict.versions.count - shown.count
        return shown.joined(separator: ", ") + (more > 0 ? " and \(more) more \(more == 1 ? "version" : "versions")" : "")
    }

    // MARK: - Once applied

    /// What was done, and what still waits as the report's warnings say.
    private func applied(_ response: Response<Report>) -> some View {
        let warnings = response.results.flatMap(\.data.report.warnings)
        let keepsOnly = !warnings.isEmpty
        return VStack(alignment: .leading, spacing: 14) {
            if let title = DecideOutcome.summary(decided, keepsOnly: keepsOnly, name: app.accounts.shortLabels(for:)) {
                NoticeRow(
                    kind: .ok,
                    title: title,
                    text: DecideOutcome.detail(decided, keepsOnly: keepsOnly, profile: profile) ?? ""
                )
            }
            ForEach(Array(warnings.enumerated()), id: \.offset) { _, line in
                let notice = WarningNotice.split(line)
                NoticeRow(kind: .wait, title: notice.title, text: notice.text)
            }
        }
    }

    static func symbol(_ kind: SyncKind) -> String {
        switch kind {
        case .chat: Screen.chats.systemImage
        case .task: Screen.tasks.systemImage
        case .environment: Screen.environments.systemImage
        case .unknown: "questionmark.square.dashed"
        }
    }
}

/// The environment a compare dialog is about.
struct CompareTarget: Identifiable, Hashable {
    let profile: String
    let key: String

    var id: String { "\(profile)\u{0}\(key)" }
}

/// Rows that scroll inside a fixed height once there are more than `limit`, so a dialog keeps
/// its size with three rows or with dozens.
struct ScrollingRows<Content: View>: View {
    let count: Int
    let limit: Int
    let height: CGFloat
    @ViewBuilder var content: () -> Content

    var body: some View {
        if count > limit {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) { content() }
                    .padding(.trailing, 10)
            }
            .frame(height: height)
        } else {
            VStack(alignment: .leading, spacing: 0) { content() }
        }
    }
}

/// Remove, Keep or Put back for one deleted item, as one small pill. A part that cannot be
/// chosen now stays visible, switched off, with the reason as tooltip. Clicking the chosen part
/// again takes the choice back.
struct DecisionChoice: View {
    let selection: SyncDecision?
    let problem: (SyncDecision) -> String?
    /// What the choice is for, for VoiceOver.
    let name: String
    let choose: (SyncDecision?) -> Void

    var body: some View {
        HStack(spacing: 0) {
            ForEach(SyncDecision.allCases, id: \.self) { decision in
                part(decision)
            }
        }
        .padding(2)
        .background(Color.primary.opacity(0.06), in: Capsule())
        .fixedSize()
        .accessibilityElement(children: .contain)
        .accessibilityLabel("What happens to \(name)")
    }

    private func part(_ decision: SyncDecision) -> some View {
        let isOn = selection == decision
        let problem = problem(decision)
        return Button {
            choose(isOn ? nil : decision)
        } label: {
            Text(decision.title)
                .fontWeight(isOn ? .semibold : .regular)
                .lineLimit(1)
                .padding(.horizontal, 11)
                .padding(.vertical, 3)
                .background {
                    if isOn {
                        Capsule()
                            .fill(Color(nsColor: .controlBackgroundColor))
                            .shadow(color: .black.opacity(0.18), radius: 1.5, y: 1)
                    }
                }
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .foregroundStyle(problem == nil ? AnyShapeStyle(.primary) : AnyShapeStyle(.tertiary))
        .disabled(problem != nil)
        .help(problem ?? (isOn ? "Chosen. Click again to take the choice back." : Self.meaning(decision)))
        .accessibilityAddTraits(isOn ? .isSelected : [])
        .accessibilityHint(problem ?? Self.meaning(decision))
    }

    static func meaning(_ decision: SyncDecision) -> String {
        switch decision {
        case .remove: "It goes from the other accounts too."
        case .keep: "It stays where it still is, and you are not asked again."
        case .restore: "It returns to the account you deleted it in."
        }
    }
}
