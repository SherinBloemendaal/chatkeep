import ChatkeepKit
import SwiftUI

/// One environment that differs between accounts, every version side by side. Pick a version and
/// Use This Version shows what it changes, the tool's own lines, before Apply gives it to every
/// account; Keep Them Apart leaves each account its own and runs at once, as it only changes what
/// Chatkeep records. `EnvironmentCompareFlow` keeps the pick and the run.
struct EnvironmentCompareSheet: View {
    let profile: String
    /// `env:NAME`, as `claude sync pending` lists the environment.
    let key: String
    @State private var compare: EnvironmentCompareFlow
    /// How many accounts were to get the version when its preview ran.
    @State private var receivedBy = 0
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    init(profile: String, key: String) {
        self.profile = profile
        self.key = key
        _compare = State(initialValue: EnvironmentCompareFlow(profile: profile, key: key))
    }

    static let help = "An environment is a saved way to start work in the Claude app: folders, model and effort. Pick the version every account gets, or keep them apart."

    private var current: SyncPending.Conflict? {
        app.accounts.pendingProfile(profile)?.conflicts.first { $0.key == key }
    }

    /// The `account/organization` members of the profile, who would get a version.
    private var members: [String]? {
        app.accounts.profiles.value?.profiles.first { $0.name == profile }?.accounts.map(\.member)
    }

    /// The members that deleted the environment, who would not get it.
    private var deletedIn: [String] {
        app.accounts.pendingProfile(profile)?.chats.first { $0.chat == key }?.deletedIn ?? []
    }

    /// Everything a reload can change that a preview depends on.
    private struct Reload: Equatable {
        let conflict: SyncPending.Conflict?
        let members: [String]?
        let deletedIn: [String]
    }

    private var reload: Reload {
        Reload(conflict: current, members: members, deletedIn: deletedIn)
    }

    private func show(_ reload: Reload) {
        compare.show(reload.conflict, members: reload.members, deletedIn: reload.deletedIn)
    }

    private var flow: WriteFlow<Report> { compare.flow }
    private var conflict: SyncPending.Conflict? { compare.conflict }

    /// Room for two or three versions next to each other; more scroll sideways.
    private var width: CGFloat {
        switch conflict?.versions.count ?? 2 {
        case ...1: 620
        case 2: 760
        default: 980
        }
    }

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 6) {
                Text(title).font(.title2.weight(.semibold))
                HelpTip(text: Self.help)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding([.horizontal, .top], 20)
            .padding(.bottom, 4)

            ScrollViewReader { proxy in
                ScrollView {
                    content
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(20)
                }
                .onChange(of: compare.preview != nil) { _, shown in
                    if shown { withAnimation(.smooth) { proxy.scrollTo(Self.previewID, anchor: .top) } }
                }
            }
            .frame(maxHeight: .infinity)

            buttons
                .padding(.horizontal, 20)
                .padding(.vertical, 14)
        }
        .frame(minWidth: width, idealWidth: width, maxWidth: .infinity, minHeight: 380, idealHeight: 600, maxHeight: .infinity)
        .groundBackground()
        .interactiveDismissDisabled(flow.isBusy)
        .onAppear {
            compare.reloadWaiting = { app.accounts.loadPending() }
            show(reload)
        }
        .onChange(of: reload) { _, now in show(now) }
        .task {
            // The chips name the accounts, and the count of accounts that get a version needs
            // the members of the profile.
            if !app.accounts.list.hasLoaded { app.accounts.loadAll() }
        }
    }

    private static let previewID = "preview"

    // MARK: - Title and content

    private var title: String {
        guard let conflict else { return "Compare Environment" }
        guard case .applied(let response) = flow.stage, let ran = compare.ran else { return conflict.compareDialogTitle }
        switch ran {
        case .use:
            return response.results.allSatisfy(\.data.report.warnings.isEmpty)
                ? "\(conflict.title) Is the Same Everywhere"
                : "Version Chosen for \(conflict.title)"
        case .keepApart:
            return conflict.hasOneVersion ? "\(conflict.title) Stays Out of Those Accounts" : "\(conflict.title) Is Kept Apart"
        }
    }

    @ViewBuilder
    private var content: some View {
        if let conflict {
            switch flow.stage {
            case .applying, .queueing:
                InlineProgress(text: runningText(conflict))
            case .applied(let response):
                applied(response, conflict: conflict)
            case .failed(let error, _):
                VStack(alignment: .leading, spacing: 14) {
                    ErrorBanner(error: error)
                    versions(conflict)
                }
            case .editing, .previewing, .previewed, .queued:
                VStack(alignment: .leading, spacing: 14) {
                    if let changed = compare.changedNotice {
                        NoticeBanner(kind: .decide, title: changed, text: "Nothing was changed.")
                    }
                    if let line = conflict.agreementLine {
                        NoticeBanner(kind: .decide, title: line, text: "")
                    }
                    versions(conflict)
                    if let alsoTitle = conflict.alsoChangesTitle, compare.picked != nil {
                        NoticeBanner(kind: .decide, title: alsoTitle, text: conflict.alsoChangesText)
                    }
                    // Also for a setting a newer tool names and this app has no row for.
                    if !conflict.hasOneVersion, conflict.differs.contains(where: { $0 == .other || !$0.isKnown }) {
                        Text("The versions also differ in a setting not shown here.")
                            .foregroundStyle(.secondary)
                    }
                    previewSection
                        .id(Self.previewID)
                }
            }
        } else {
            Text(app.accounts.pending.hasLoaded
                ? "This environment no longer differs between the accounts of \(profile)."
                : "Reading what waits\u{2026}")
                .foregroundStyle(.secondary)
        }
    }

    /// The dry run of Use This Version: the tool's own lines, as the decide dialog shows them.
    @ViewBuilder
    private var previewSection: some View {
        if case .previewing = flow.stage {
            InlineProgress(text: "Checking what would change\u{2026}") { compare.stopPreview() }
        } else if let preview = compare.preview {
            VStack(alignment: .leading, spacing: 14) {
                if compare.isStale {
                    Label("Something changed since this preview. Use This Version shows a new one.", systemImage: "arrow.triangle.2.circlepath")
                        .foregroundStyle(Theme.warning)
                }
                ReportList(response: preview, heading: "Preview: nothing has changed yet")
            }
        }
    }

    private func runningText(_ conflict: SyncPending.Conflict) -> String {
        switch compare.ran {
        case .use:
            switch receivedBy {
            case 0: return "Using this version\u{2026}"
            case 1: return "Giving 1 account this version\u{2026}"
            case let count: return "Giving \(count) accounts this version\u{2026}"
            }
        case .keepApart, nil:
            return conflict.hasOneVersion ? "Keeping it out of those accounts\u{2026}" : "Keeping the versions apart\u{2026}"
        }
    }

    /// What was done, and what the report warns about.
    private func applied(_ response: Response<Report>, conflict: SyncPending.Conflict) -> some View {
        let warnings = response.results.flatMap(\.data.report.warnings)
        return VStack(alignment: .leading, spacing: 10) {
            switch compare.ran {
            case .use(let account):
                let holders = conflict.versions.first { $0.accounts.contains(account) }?.accounts ?? [account]
                let names = app.accounts.shortLabels(for: holders)
                if warnings.isEmpty {
                    NoticeBanner(
                        kind: .ok,
                        title: receivedBy == 0
                            ? "Every account has the version of \(names)"
                            : "\(receivedBy == 1 ? "1 account" : "\(receivedBy) accounts") got the version of \(names)",
                        text: "A backup from before this change is kept. Restore Backup puts it back."
                    )
                } else {
                    NoticeBanner(kind: .ok, title: "You chose the version of \(names)", text: "")
                }
            case .keepApart:
                NoticeBanner(
                    kind: .ok,
                    title: conflict.hasOneVersion ? "It stays out of the accounts that do not have it" : "Every account keeps its own version",
                    text: conflict.hasOneVersion
                        ? "You are asked again only when it changes."
                        : "You are asked again only when one of the versions changes."
                )
            case nil:
                EmptyView()
            }
            ForEach(Array(warnings.enumerated()), id: \.offset) { _, line in
                let notice = WarningNotice.split(line)
                NoticeBanner(kind: .wait, title: notice.title, text: notice.text)
            }
        }
    }

    // MARK: - Versions

    /// Two or three versions share the width; more scroll sideways.
    @ViewBuilder
    private func versions(_ conflict: SyncPending.Conflict) -> some View {
        if conflict.versions.count <= 3 {
            HStack(alignment: .top, spacing: 14) {
                ForEach(conflict.versions.indices, id: \.self) { index in
                    card(index, of: conflict)
                        .frame(maxWidth: conflict.hasOneVersion ? 420 : .infinity, alignment: .leading)
                }
            }
        } else {
            ScrollView(.horizontal) {
                HStack(alignment: .top, spacing: 14) {
                    ForEach(conflict.versions.indices, id: \.self) { index in
                        card(index, of: conflict).frame(width: 300)
                    }
                }
                .padding(4)
            }
        }
    }

    /// One version: the accounts that hold it, when it was used, and its settings, the ones
    /// that differ marked. A click picks it, except while a run goes, after it, and while its
    /// failure shows.
    private func card(_ index: Int, of conflict: SyncPending.Conflict) -> some View {
        let version = conflict.versions[index]
        let isPicked = compare.picked == version
        return Button {
            compare.pick(version)
        } label: {
            VStack(alignment: .leading, spacing: 8) {
                HStack(alignment: .top, spacing: 8) {
                    tick(isPicked)
                    WrappingLayout(spacing: 5, lineSpacing: 5) {
                        ForEach(version.accounts, id: \.self) { member in
                            let name = app.accounts.label(for: member)
                            Pill(text: name, color: isPicked ? .green : .secondary, truncates: true)
                                .help(name)
                        }
                    }
                }
                Text(Self.used(version.environment.lastUsed))
                    .font(.caption)
                    .foregroundStyle(.secondary)
                VStack(alignment: .leading, spacing: 1) {
                    ForEach(rows(conflict)) { row in
                        cell(row, in: index, of: conflict)
                    }
                }
            }
            .padding(12)
            .frame(maxWidth: .infinity, alignment: .leading)
            .sectionCard()
            .overlay {
                if isPicked {
                    RoundedRectangle(cornerRadius: Theme.sectionRadius, style: .continuous)
                        .strokeBorder(Color.accentColor, lineWidth: 2)
                }
            }
            .contentShape(RoundedRectangle(cornerRadius: Theme.sectionRadius, style: .continuous))
        }
        .buttonStyle(.plain)
        .disabled(compare.cardsLocked)
        .accessibilityAddTraits(isPicked ? .isSelected : [])
        .accessibilityLabel("The version of \(app.accounts.shortLabels(for: version.accounts))")
        .accessibilityHint("Picks this version")
        .help(cardHelp(isPicked: isPicked))
    }

    private func cardHelp(isPicked: Bool) -> String {
        if compare.isFailed { return "Try Again repeats what failed. Cancel to choose again." }
        if flow.isBusy { return "Wait until this is done." }
        return isPicked ? "This version is picked" : "Pick this version"
    }

    private func tick(_ isPicked: Bool) -> some View {
        ZStack {
            if isPicked {
                Circle().fill(Color.accentColor)
                Image(systemName: "checkmark")
                    .font(.system(size: 9, weight: .bold))
                    .foregroundStyle(.white)
            } else {
                Circle().strokeBorder(Color.primary.opacity(0.28), lineWidth: 1.5)
            }
        }
        .frame(width: 18, height: 18)
        .accessibilityHidden(true)
    }

    /// One setting of one version. A setting that differs is marked, as warnings are.
    private func cell(_ row: Row, in index: Int, of conflict: SyncPending.Conflict) -> some View {
        let lines = row.values[index]
        let height = row.values.map(\.count).max() ?? 1
        // With one version there is nothing next to it to differ from, but `differs` names the
        // settings that stand in the way in the other accounts.
        let differs = conflict.differs.contains(row.field)
        return HStack(alignment: .firstTextBaseline, spacing: 10) {
            Text(row.label)
                .foregroundStyle(.secondary)
                .frame(width: 96, alignment: .leading)
            VStack(alignment: .leading, spacing: 2) {
                // Every card gets as many lines as the longest value of the row, so the rows
                // stay level side by side.
                ForEach(0..<height, id: \.self) { line in
                    if line < lines.count {
                        Text(lines[line])
                            .lineLimit(1)
                            .truncationMode(.middle)
                            .help(lines[line])
                    } else {
                        Text(" ").accessibilityHidden(true)
                    }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(.horizontal, 6)
        .padding(.vertical, 4)
        .background(differs ? Theme.warning.opacity(0.13) : .clear, in: RoundedRectangle(cornerRadius: 6))
        .accessibilityElement(children: .combine)
        .accessibilityValue(differs ? "Differs" : "")
    }

    // MARK: - Rows

    /// A setting and its value in each version, one line per entry.
    private struct Row: Identifiable {
        let label: String
        let field: EnvironmentSummary.Field
        let values: [[String]]

        var id: String { label }
    }

    /// The settings to compare. Folder settings and fast mode show when any version has them;
    /// where it runs and the name only when they differ.
    private func rows(_ conflict: SyncPending.Conflict) -> [Row] {
        let summaries = conflict.versions.map(\.environment)
        let differs = Set(conflict.differs)
        var rows = [
            Row(label: "Folder", field: .cwd, values: summaries.map { [$0.cwd.map(Format.path) ?? "None"] }),
            Row(label: "Also opens", field: .folders, values: summaries.map { $0.folders.isEmpty ? ["None"] : $0.folders.map(Format.path) }),
        ]
        if differs.contains(.folderSettings) || summaries.contains(where: { !$0.folderSettings.isEmpty }) {
            rows.append(Row(label: "Folder settings", field: .folderSettings, values: summaries.map(Self.folderSettings)))
        }
        rows.append(Row(label: "Model", field: .model, values: summaries.map { [$0.model.map(EnvironmentSummary.modelName) ?? "Default"] }))
        rows.append(Row(label: "Effort", field: .effort, values: summaries.map { [$0.effort.map(EnvironmentSummary.effortName) ?? "Default"] }))
        rows.append(Row(label: "Worktree", field: .worktree, values: summaries.map { [Self.onOff($0.worktree)] }))
        if differs.contains(.fastMode) || summaries.contains(where: { $0.fastMode != nil }) {
            rows.append(Row(label: "Fast mode", field: .fastMode, values: summaries.map { [Self.onOff($0.fastMode)] }))
        }
        if differs.contains(.target) {
            rows.append(Row(label: "Runs on", field: .target, values: summaries.map { [$0.target ?? "Default"] }))
        }
        if differs.contains(.name) {
            rows.append(Row(label: "Name", field: .name, values: summaries.map { [$0.name] }))
        }
        return rows
    }

    /// `~/projects/api: worktree on, from main`, one line per folder.
    private static func folderSettings(_ summary: EnvironmentSummary) -> [String] {
        guard !summary.folderSettings.isEmpty else { return ["None"] }
        return summary.folderSettings.sorted { $0.key < $1.key }.map { path, setting in
            var parts: [String] = []
            if let worktree = setting.worktree { parts.append(worktree ? "worktree on" : "worktree off") }
            if let branch = setting.branch { parts.append("from \(branch)") }
            return "\(Format.path(path)): \(parts.isEmpty ? "default" : parts.joined(separator: ", "))"
        }
    }

    /// A switch the app may leave to its own default.
    private static func onOff(_ value: Bool?) -> String {
        switch value {
        case true?: "On"
        case false?: "Off"
        case nil: "Default"
        }
    }

    // MARK: - Buttons

    /// How many accounts get the picked version: an environment belongs to the account, so the
    /// organizations of one account count once.
    private func receivingAccounts(_ conflict: SyncPending.Conflict) -> Int? {
        guard let index = compare.pickedIndex else { return nil }
        return conflict.receivingAccounts(of: index, profileMembers: members, deletedIn: deletedIn)
    }

    private func previewUse(_ conflict: SyncPending.Conflict) {
        receivedBy = receivingAccounts(conflict) ?? 0
        compare.previewUse(with: app.runner)
    }

    @ViewBuilder
    private var buttons: some View {
        GlassGroup(spacing: 8) {
            HStack(spacing: 8) {
                if let conflict, !flow.isBusy, !flow.isFinished, !compare.isFailed, !conflict.waits,
                   let count = receivingAccounts(conflict), let line = SyncPending.Conflict.receiversLine(count) {
                    Text(line)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
                if flow.isFinished || conflict == nil {
                    if case .use = compare.ran, flow.isFinished {
                        Button("Show in Activity") {
                            app.screen = .activity
                            dismiss()
                        }
                        .secondaryActionStyle()
                        .help("See every change of the sync in Activity")
                    }
                    Button("Done") { dismiss() }
                        .primaryActionStyle()
                        .keyboardShortcut(.defaultAction)
                } else if let conflict {
                    choiceButtons(conflict)
                }
            }
            .controlSize(.large)
        }
    }

    @ViewBuilder
    private func choiceButtons(_ conflict: SyncPending.Conflict) -> some View {
        let step = compare.nextStep
        Button("Cancel", role: .cancel) { dismiss() }
            .secondaryActionStyle()
            .keyboardShortcut(.cancelAction)
            .disabled(flow.isBusy)
            .help(compare.isFailed ? "Close without trying again. Nothing more changes." : "Close without choosing. Nothing changes.")
        if compare.isFailed {
            // The other choices stay in view, switched off, while the failure shows; Try Again
            // repeats exactly what failed, on the newest list.
            let locked = "Try Again repeats what failed. Cancel to choose again."
            Button(conflict.keepApartTitle) {}
                .secondaryActionStyle()
                .disabled(true)
                .help(locked)
            Button("Use This Version") {}
                .secondaryActionStyle()
                .disabled(true)
                .help(locked)
            Button("Try Again") {
                compare.tryAgain(with: app.runner) { app.dataChanged() }
            }
            .primaryActionStyle()
            .keyboardShortcut(.defaultAction)
            .help(compare.ran == .keepApart
                ? "Keep them apart again"
                : "Check again what using this version would change. Nothing changes yet.")
        } else {
            Button(conflict.keepApartTitle) {
                compare.keepApart(with: app.runner) { app.dataChanged() }
            }
            .secondaryActionStyle()
            .disabled(flow.isBusy)
            .help(conflict.hasOneVersion
                ? "The accounts that do not have it go on without it. You are asked again when it changes."
                : "Each account keeps its own version. You are asked again when one of them changes.")
            if step == .apply {
                Button("Apply") {
                    compare.apply(with: app.runner) { app.dataChanged() }
                }
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .help("Make the changes shown in the preview")
            } else {
                let problem = compare.useProblem
                Button("Use This Version") { previewUse(conflict) }
                    .actionStyle(prominent: problem == nil)
                    .keyboardShortcut(step == .preview ? .defaultAction : nil)
                    .disabled(problem != nil || flow.isBusy)
                    .help(problem ?? "See what giving every account of \(profile) this version changes. Nothing changes yet.")
            }
        }
    }

    // MARK: - When it was used

    /// `Used today at 09:12`, `Used yesterday at 18:40`, `Used 3 weeks ago`, or `Never used`.
    private static func used(_ date: Date?) -> String {
        guard let date else { return "Never used" }
        let calendar = Calendar.current
        guard calendar.isDateInToday(date) || calendar.isDateInYesterday(date) else {
            return "Used \(Format.day(date))"
        }
        return "Used \(Format.day(date)) at \(date.formatted(date: .omitted, time: .shortened))"
    }
}
