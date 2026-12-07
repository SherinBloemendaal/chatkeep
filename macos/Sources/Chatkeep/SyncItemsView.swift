import ChatkeepKit
import SwiftUI

/// The chats, scheduled tasks and environments of the sync profiles, read once with
/// `claude sync items` for the three screens and their badges.
@Observable
final class SyncItemsModel {
    let runner: ChatkeepRunner
    let items = Loadable<SyncItems>()
    private var filters: [SyncItems.Part: SyncItemFilter] = [:]
    private var selections: [SyncItems.Part: SyncItemRow.ID] = [:]

    init(runner: ChatkeepRunner) {
        self.runner = runner
    }

    func load() {
        items.load(CLI.syncItems(), with: runner) { $0.data }
    }

    /// Reads the items again, what the banners take from `claude sync pending`, and whether the
    /// Claude app runs, which Restore Backup depends on.
    func reload(with accounts: AccountsModel) {
        load()
        if accounts.list.hasLoaded {
            accounts.loadPending()
            accounts.list.load(CLI.accounts(), with: runner) { $0.data }
        } else {
            accounts.loadAll()
        }
    }

    func filter(_ part: SyncItems.Part) -> SyncItemFilter {
        filters[part] ?? .all
    }

    func setFilter(_ filter: SyncItemFilter, for part: SyncItems.Part) {
        filters[part] = filter
    }

    func selection(_ part: SyncItems.Part) -> SyncItemRow.ID? {
        selections[part]
    }

    func select(_ id: SyncItemRow.ID?, in part: SyncItems.Part) {
        selections[part] = id
    }

    var profiles: [SyncItems.Profile] { items.value?.profiles ?? [] }

    /// The rows of one part that show, grouped per profile. A profile that could not be read
    /// has none.
    func groups(_ part: SyncItems.Part) -> [SyncItemGroup] {
        profiles.map { profile in
            SyncItemGroup(
                profile: profile.name,
                rows: filter(part).rows(profile.items(part)).map { SyncItemRow(profile: profile.name, item: $0) }
            )
        }
    }

    /// The selected row, if it still shows.
    func selectedRow(_ part: SyncItems.Part) -> SyncItemRow? {
        guard let id = selection(part) else { return nil }
        return groups(part).flatMap(\.rows).first { $0.id == id }
    }

    /// The items of one part over every profile, whatever the filter.
    func allItems(_ part: SyncItems.Part) -> [SyncItems.Item] {
        profiles.flatMap { $0.items(part) }
    }
}

/// One row: an item of one profile.
struct SyncItemRow: Identifiable, Hashable {
    let profile: String
    let item: SyncItems.Item

    var id: String { "\(profile)\u{0}\(item.key)" }
}

/// The rows of one profile, under its name when there are several.
struct SyncItemGroup: Identifiable {
    let profile: String
    let rows: [SyncItemRow]

    var id: String { profile }
}

/// The Chats, Scheduled Tasks or Environments screen: one table with the accounts counted in one
/// column, every account of the selected row by name under it, and where each item stands.
struct SyncItemsView: View {
    let model: SyncItemsModel
    let part: SyncItems.Part
    @Environment(AppModel.self) private var app

    var body: some View {
        content
            .safeAreaInset(edge: .top, spacing: 0) {
                VStack(spacing: 0) {
                    if let error = model.items.error {
                        BannerStack {
                            ErrorNotice(error: error, retry: { model.reload(with: app.accounts) }, dismiss: { model.items.error = nil })
                        }
                    }
                    if model.items.hasLoaded {
                        SyncItemBanners(model: model, part: part)
                    }
                }
            }
            .pageTitle(part.screenTitle, help: part.pageHelp)
            .toolbar { toolbar }
            .task {
                if !model.items.hasLoaded, !model.items.isLoading { model.load() }
                // The accounts column and the banners name the accounts, and Sync Now lists the
                // profiles: both come from the accounts screen's reads.
                if !app.accounts.list.hasLoaded { app.accounts.loadAll() }
            }
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        let profiles = model.profiles
        let groups = model.groups(part)
        if !model.items.hasLoaded {
            if model.items.isLoading || model.items.error == nil {
                LoadingView(text: part.loadingText)
            } else {
                nothingToShow
            }
        } else if profiles.isEmpty {
            ContentUnavailableView {
                Label("No Sync Profile", systemImage: part.symbol)
            } description: {
                Text("\(part.capitalizedPlural) sync between the accounts of a profile. Make a profile on the Accounts page first.")
            } actions: {
                Button("Go to Accounts") { app.screen = .accounts }
                    .primaryActionStyle()
            }
        } else if profiles.allSatisfy({ $0.readError(part) != nil }) {
            nothingToShow
        } else if groups.allSatisfy(\.rows.isEmpty) {
            let filter = model.filter(part)
            ContentUnavailableView(
                filter.emptyTitle(part),
                systemImage: filter == .waiting ? "pause.circle" : part.symbol,
                description: Text(filter.emptyText(part))
            )
        } else {
            SyncItemsTable(model: model, part: part, groups: groups.filter { !$0.rows.isEmpty }, showsProfiles: profiles.count > 1)
        }
    }

    private var nothingToShow: some View {
        ContentUnavailableView(
            "No \(part.screenTitle) to Show",
            systemImage: part.symbol,
            description: Text("They show again once the list can be read.")
        )
    }

    // MARK: - Toolbar

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            ToolbarFilterMenu(selection: Binding(get: { model.filter(part) }, set: { model.setFilter($0, for: part) }))
            if part == .chats {
                ToolbarIconButton("Show in Projects", systemImage: "folder", problem: showInProjectsProblem) { showInProjects() }
            }
            if part == .environments {
                ToolbarIconButton("Compare", systemImage: "rectangle.split.2x1", problem: compareProblem) { compare() }
                ToolbarIconButton(
                    "Restore Backup",
                    systemImage: "clock.arrow.circlepath",
                    problem: EnvironmentRestoreAvailability.problem(app: app.accounts.list.value?.app)
                ) {
                    app.present(.restoreEnvironments)
                }
            }
            ToolbarIconButton("Refresh", systemImage: "arrow.clockwise") { model.reload(with: app.accounts) }
        }
        ToolbarGap()
        ToolbarItem(placement: .primaryAction) {
            SyncNowToolbarButton(problem: app.accounts.syncNowProblem) { app.present(.syncNow(profile: nil)) }
        }
    }

    // MARK: - Show in Projects

    private var showInProjectsProblem: String? {
        guard let row = model.selectedRow(.chats) else { return "Select a chat first." }
        guard row.item.folder != nil else { return "Chatkeep does not know the folder of this chat." }
        return app.projects.list.hasLoaded ? nil : "Reading the projects…"
    }

    private func showInProjects() {
        guard let folder = model.selectedRow(.chats)?.item.folder else { return }
        let url = URL(filePath: folder, directoryHint: .isDirectory)
        if app.projects.reveal(folder: url) {
            app.screen = .projects
        } else {
            app.notice = ChatkeepError(
                kind: .failed,
                message: "No project is kept for \(Format.path(folder)).",
                hint: "The chat's transcript is not on this Mac, or the projects list is older than the chat. Refresh the Projects screen and try again."
            )
        }
    }

    // MARK: - Compare

    /// The environment that differs between accounts in the selected row.
    private var selectedConflict: (profile: String, conflict: SyncPending.Conflict)? {
        guard let row = model.selectedRow(.environments),
              let conflict = app.accounts.pendingProfile(row.profile)?.conflicts.first(where: { $0.key == row.item.key })
        else { return nil }
        return (row.profile, conflict)
    }

    private var compareProblem: String? {
        guard let row = model.selectedRow(.environments) else { return "Select an environment that differs between accounts first." }
        if selectedConflict != nil { return nil }
        switch row.item.status {
        case .inSync: return "Every account has the same version of this environment."
        case .keptApart: return "You keep the versions of this environment apart. Chatkeep asks again once one of them changes."
        case .toDecide:
            return app.accounts.pending.hasLoaded
                ? "This environment was deleted in one account. Decide on it with Decide… in the banner."
                : "Reading what waits for a decision…"
        default: return "There are no versions to compare for this environment."
        }
    }

    private func compare() {
        guard let (profile, conflict) = selectedConflict else { return }
        app.present(.compareEnvironment(profile: profile, key: conflict.key))
    }
}

/// The table of one screen: the item, its own columns, the accounts counted, and the status,
/// with every account of the selected row by name in a strip under it.
struct SyncItemsTable: View {
    let model: SyncItemsModel
    let part: SyncItems.Part
    let groups: [SyncItemGroup]
    /// Several profiles: each group under its name.
    let showsProfiles: Bool
    @Environment(AppModel.self) private var app

    private var selection: Binding<SyncItemRow.ID?> {
        Binding(get: { model.selection(part) }, set: { model.select($0, in: part) })
    }

    var body: some View {
        // The table and the strip of the selected row share one section.
        VStack(spacing: 0) {
            Group {
                switch part {
                case .chats: chats
                case .tasks: tasks
                case .environments: environments
                }
            }
            .sectionTableStyle()
            strip
        }
        .tableSection()
    }

    @TableRowBuilder<SyncItemRow>
    private var rows: some TableRowContent<SyncItemRow> {
        ForEach(groups) { group in
            if showsProfiles {
                Section(group.profile) {
                    ForEach(group.rows) { TableRow($0) }
                }
            } else {
                ForEach(group.rows) { TableRow($0) }
            }
        }
    }

    private var chats: some View {
        Table(of: SyncItemRow.self, selection: selection) {
            TableColumn("Chat") { row in
                Text(row.item.name).lineLimit(1).help(row.item.title ?? row.item.key)
            }
            .width(min: 160, ideal: 260)
            TableColumn("Project") { row in
                if let folder = row.item.folder {
                    Text(URL(filePath: folder).lastPathComponent)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .help(Format.path(folder))
                }
            }
            .width(min: 90, ideal: 140)
            accountColumns
            TableColumn("Last Change") { row in
                if let changed = row.item.changedAt {
                    Text(Format.relative(changed)).foregroundStyle(.secondary).help(Format.date(changed))
                }
            }
            .width(min: 90, ideal: 120)
            statusColumn
        } rows: {
            rows
        }
    }

    private var tasks: some View {
        Table(of: SyncItemRow.self, selection: selection) {
            TableColumn("Scheduled Task") { row in
                Text(row.item.name).lineLimit(1).help(row.item.title ?? row.item.key)
            }
            .width(min: 160, ideal: 240)
            TableColumn("Runs") { row in
                if let words = row.item.schedule?.words() {
                    // A schedule the words cannot say shows as custom; its timing only here.
                    Text(words).foregroundStyle(.secondary).lineLimit(1)
                        .help(row.item.schedule?.customTiming().map { "Timing as the Claude app stores it: \($0)" } ?? words)
                }
            }
            .width(min: 110, ideal: 160)
            TableColumn("On") { row in
                if let enabled = row.item.enabled {
                    SwitchMark(isOn: enabled)
                }
            }
            .width(44)
            accountColumns
            TableColumn("Last Run") { row in
                if let run = row.item.lastRun {
                    Text(Format.date(run)).foregroundStyle(.secondary)
                }
            }
            .width(min: 110, ideal: 160)
            statusColumn
        } rows: {
            rows
        }
    }

    private var environments: some View {
        Table(of: SyncItemRow.self, selection: selection) {
            TableColumn("Name") { row in
                let name = Text(row.item.environment?.name ?? row.item.name).lineLimit(1)
                if let previous = row.item.previousName {
                    name.help("Renamed from \u{201C}\(previous)\u{201D}")
                } else {
                    name
                }
            }
            .width(min: 120, ideal: 180)
            TableColumn("Folders") { row in
                let folders = Self.folders(of: row.item.environment)
                Text(folders.map(Format.path).joined(separator: ", "))
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(folders.map(Format.path).joined(separator: "\n"))
            }
            .width(min: 160, ideal: 280)
            accountColumns
            TableColumn("Last Used") { row in
                if let used = row.item.environment?.lastUsed {
                    Text(Format.date(used)).foregroundStyle(.secondary)
                }
            }
            .width(min: 90, ideal: 130)
            statusColumn
        } rows: {
            rows
        }
    }

    /// The folder work starts in, then the other folders, each once.
    static func folders(of environment: EnvironmentSummary?) -> [String] {
        guard let environment else { return [] }
        var folders: [String] = []
        for folder in [environment.cwd].compactMap(\.self) + environment.folders where !folders.contains(folder) {
            folders.append(folder)
        }
        return folders
    }

    private var accountColumns: some TableColumnContent<SyncItemRow, Never> {
        TableColumn("Accounts") { (row: SyncItemRow) in
            AccountTallyCell(tally: AccountTally(entries(of: row), versions: versions(of: row)))
        }
        .width(min: 150, ideal: 220)
    }

    /// Every member of the row's profile, by name, and how it holds the row.
    private func entries(of row: SyncItemRow) -> [AccountEntry] {
        let members = model.profiles.first { $0.name == row.profile }?.accounts ?? []
        return row.item.entries(members: members) { app.accounts.label(for: $0) }
    }

    /// How many versions an environment that differs has, as `claude sync pending` lists them.
    private func versions(of row: SyncItemRow) -> Int? {
        app.accounts.pendingProfile(row.profile)?.conflicts.first { $0.key == row.item.key }?.versions.count
    }

    /// The strip under the table: every account of the selected row by name. Nothing selected:
    /// no strip.
    @ViewBuilder
    var strip: some View {
        if let row = model.selectedRow(part) {
            AccountStrip(title: row.item.environment?.name ?? row.item.name, entries: entries(of: row)) { entry in
                entry.mark == .unknown ? "The list of \(entry.name) cannot be read." : nil
            }
        }
    }

    private var statusColumn: some TableColumnContent<SyncItemRow, Never> {
        TableColumn("Status") { row in
            SyncStatusPill(item: row.item, part: part, help: statusHelp(row.item))
        }
        .width(min: 90, ideal: 130)
    }

    /// Why a row stands where it does, for the tooltip on its status.
    private func statusHelp(_ item: SyncItems.Item) -> String {
        // A task that stays off in an account because it runs in the cloud there.
        if part == .tasks, !item.keptOffInCloud.isEmpty {
            let accounts = NameList.sentence(item.keptOffInCloud.map { app.accounts.label(for: $0) })
            let one = item.keptOffInCloud.count == 1
            return "\(accounts) \(one ? "runs" : "run") this task in the cloud. Switching it on here would run it twice, so it stays off in \(one ? "that account" : "those accounts")."
        }
        switch item.status {
        case .inSync:
            switch part {
            case .environments: return "Every account has the same version of this environment."
            case .tasks: return "Every account has the same version of this scheduled task."
            case .chats: return "Every account lists this chat."
            }
        case .ready: return "The next sync makes this change."
        case .waits:
            var reasons: [String] = []
            for reason in item.waits {
                let text = SyncWaitNotice.make(reason, part: part, count: 1, accounts: nil).statusText
                if !reasons.contains(text) { reasons.append(text) }
            }
            return reasons.isEmpty ? "Waits for the Claude app." : reasons.joined(separator: " ")
        case .toDecide: return "Waits for your decision. Nothing changes until you choose."
        case .keptApart: return "You keep the versions apart. Chatkeep asks again once one of them changes."
        case .leftAlone:
            return item.importedFrom != nil
                ? "The Claude app's own import of a task of another account. The sync leaves it as it is."
                : "The accounts do not hold it alike, and the sync leaves it as it is."
        case .unknown(let raw): return "A status this version of the app does not know: \(raw)."
        }
    }
}

/// The Status column: where an item stands, why behind the tooltip.
struct SyncStatusPill: View {
    let item: SyncItems.Item
    let part: SyncItems.Part
    let help: String

    var body: some View {
        pill.help(help)
    }

    @ViewBuilder
    private var pill: some View {
        let title = item.status.title
        switch item.status {
        case .inSync: Pill(text: title, color: .green, systemImage: "checkmark")
        case .ready: Pill(text: title, color: .accentColor, systemImage: "arrow.triangle.2.circlepath")
        case .waits: Pill(text: title, color: .secondary, systemImage: "pause.fill")
        case .toDecide: Pill(text: title, color: Theme.warning, systemImage: "exclamationmark.triangle.fill")
        case .keptApart, .leftAlone, .unknown: Pill(text: title, color: .secondary)
        }
    }
}

/// Whether a scheduled task is switched on, drawn as a small switch that cannot be clicked: it
/// is switched in the Claude app.
struct SwitchMark: View {
    let isOn: Bool

    var body: some View {
        Capsule()
            .fill(isOn ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(Color.primary.opacity(0.16)))
            .frame(width: 26, height: 15)
            .overlay(alignment: isOn ? .trailing : .leading) {
                Circle().fill(.white).padding(2).shadow(color: .black.opacity(0.2), radius: 0.5, y: 0.5)
            }
            .frame(maxWidth: .infinity)
            .help(isOn ? "Switched on. Switch it in the Claude app." : "Switched off. Switch it in the Claude app.")
            .accessibilityElement()
            .accessibilityLabel(isOn ? "On" : "Off")
    }
}

/// The banners above the table: what could not be read, what needs a decision, and what
/// waits for the Claude app.
struct SyncItemBanners: View {
    let model: SyncItemsModel
    let part: SyncItems.Part
    @Environment(AppModel.self) private var app

    var body: some View {
        let unread = unreadNotices
        let decide = decisionNotices
        let waiting = waitNotices
        if !unread.isEmpty || !decide.isEmpty || !waiting.isEmpty {
            BannerStack {
                ForEach(unread, id: \.self) { notice in
                    NoticeBanner(kind: .error, title: notice.title, text: notice.text) {
                        Button("Try Again") { model.reload(with: app.accounts) }
                            .secondaryActionStyle()
                    }
                }
                ForEach(decide, id: \.title) { notice in
                    NoticeBanner(kind: .decide, title: notice.title, text: notice.text) {
                        if notice.compares.isEmpty {
                            DecideButton(part: part, profiles: notice.profiles)
                        } else {
                            CompareButton(targets: notice.compares, showsProfiles: model.profiles.count > 1)
                        }
                    }
                }
                ForEach(waiting, id: \.self) { notice in
                    NoticeBanner(kind: .wait, title: notice.title, text: notice.text)
                }
            }
        }
    }

    private struct UnreadNotice: Hashable {
        let title: String
        let text: String
    }

    /// What could not be read, one banner per reason. The Claude app keeps the environments of
    /// every account in one store, so a store that cannot be read gives every profile the same
    /// reason: those profiles share one banner.
    private var unreadNotices: [UnreadNotice] {
        var reasons: [(text: String, profiles: [String])] = []
        for profile in model.profiles {
            guard let text = profile.readError(part) else { continue }
            if let index = reasons.firstIndex(where: { $0.text == text }) {
                reasons[index].profiles.append(profile.name)
            } else {
                reasons.append((text, [profile.name]))
            }
        }
        return reasons.map { reason in
            UnreadNotice(
                title: "The \(part.plural) of \(NameList.sentence(reason.profiles)) could not be read",
                text: reason.text
            )
        }
    }

    /// The accounts whose lists the changes for `reason` are for, as `claude sync pending` names
    /// them.
    private func accounts(for reason: SyncPending.Waiting.Reason) -> String? {
        let members = (app.accounts.pending.value?.profiles ?? [])
            .flatMap(\.waiting)
            .filter { $0.reason == reason }
            .map(\.account)
        var unique: [String] = []
        for member in members where !unique.contains(member) {
            unique.append(member)
        }
        return unique.isEmpty ? nil : names(unique)
    }

    /// Account names in a sentence: at most two, then the rest counted.
    private func names(_ members: [String]) -> String {
        NameList.sentence(members.map { app.accounts.label(for: $0) })
    }

    private var waitNotices: [SyncWaitNotice] {
        SyncWaitNotice.all(model.allItems(part), part: part, accounts: accounts(for:))
    }

    private struct DecisionNotice {
        let title: String
        let text: String
        /// The profiles to decide for with Decide….
        let profiles: [String]
        /// The environments to compare with Compare…, in place of Decide….
        var compares: [(target: CompareTarget, name: String)] = []
    }

    /// What waits for a decision in this part. For environments, those that differ between
    /// accounts are compared; those deleted in one account are decided.
    private var decisionNotices: [DecisionNotice] {
        let deciding = model.profiles.flatMap { profile in
            profile.items(part).filter { $0.status == .toDecide }.map { (profile: profile.name, item: $0) }
        }
        guard !deciding.isEmpty else { return [] }
        let pending = app.accounts.pending.value?.profiles ?? []
        func conflict(_ entry: (profile: String, item: SyncItems.Item)) -> SyncPending.Conflict? {
            pending.first { $0.name == entry.profile }?.conflicts.first { $0.key == entry.item.key }
        }
        func deleted(_ entry: (profile: String, item: SyncItems.Item)) -> SyncPending.Chat? {
            pending.first { $0.name == entry.profile }?.chats.first { $0.chat == entry.item.key }
        }
        func profiles(_ entries: [(profile: String, item: SyncItems.Item)]) -> [String] {
            var names: [String] = []
            for entry in entries where !names.contains(entry.profile) {
                names.append(entry.profile)
            }
            return names
        }

        var notices: [DecisionNotice] = []
        let differing = part == .environments ? deciding.filter { conflict($0) != nil } : []
        let others = deciding.filter { entry in !differing.contains { $0.profile == entry.profile && $0.item.key == entry.item.key } }

        if !differing.isEmpty {
            let count = differing.count
            if count == 1, let entry = differing.first, let found = conflict(entry) {
                notices.append(DecisionNotice(
                    title: found.hasOneVersion ? found.compareTitle : "1 environment differs between accounts",
                    text: compareText(found),
                    profiles: [entry.profile],
                    compares: [(CompareTarget(profile: entry.profile, key: found.key), found.title)]
                ))
            } else {
                notices.append(DecisionNotice(
                    title: "\(count) environments differ between accounts",
                    text: "Each account has its own version of them. Compare them and pick the version every account gets.",
                    profiles: profiles(differing),
                    compares: differing.compactMap { entry in
                        conflict(entry).map { (CompareTarget(profile: entry.profile, key: $0.key), $0.title) }
                    }
                ))
            }
        }
        if !others.isEmpty {
            let count = others.count
            var text = "Deleted in one account while another still lists them. Nothing changes until you choose."
            if count == 1, let entry = others.first, let found = deleted(entry), !found.deletedIn.isEmpty, !found.listedIn.isEmpty {
                let listed = found.listedIn.count == 1 ? "lists" : "list"
                text = "\u{201C}\(entry.item.name)\u{201D} was deleted in \(names(found.deletedIn)) while \(names(found.listedIn)) still \(listed) it. Nothing changes until you choose."
            }
            notices.append(DecisionNotice(
                title: "\(part.counted(count)) \(count == 1 ? "needs" : "need") your decision",
                text: text,
                profiles: profiles(others)
            ))
        }
        return notices
    }

    /// What one environment that differs between accounts is about.
    private func compareText(_ conflict: SyncPending.Conflict) -> String {
        if conflict.hasOneVersion { return conflict.whyItWaits }
        if conflict.versions.count == 2, !conflict.differences.isEmpty {
            let first = names(conflict.versions[0].accounts)
            let second = names(conflict.versions[1].accounts)
            return "\u{201C}\(conflict.title)\u{201D} has other \(conflict.differences) in \(first) than in \(second). Compare them and pick the version every account gets."
        }
        return "\(conflict.whyItWaits) Compare them and pick the version every account gets."
    }
}

/// Decide… in a banner: straight to the decision sheet of one screen's items for one profile,
/// a menu of the profiles for several.
struct DecideButton: View {
    let part: SyncItems.Part
    let profiles: [String]
    @Environment(AppModel.self) private var app

    var body: some View {
        if profiles.count == 1, let profile = profiles.first {
            Button("Decide\u{2026}") { app.present(.decideSyncItems(profile: profile, part: part)) }
                .primaryActionStyle()
        } else {
            Menu("Decide\u{2026}") {
                ForEach(profiles, id: \.self) { profile in
                    Button(profile) { app.present(.decideSyncItems(profile: profile, part: part)) }
                }
            }
            .pillMenuStyle(prominent: true)
            .fixedSize()
            .help("Choose the profile to decide for")
        }
    }
}

/// Compare… in a banner: straight to the versions of one environment, a menu of the
/// environments for several.
struct CompareButton: View {
    let targets: [(target: CompareTarget, name: String)]
    /// Several profiles: each environment with its profile, as the same name can be in both.
    let showsProfiles: Bool
    @Environment(AppModel.self) private var app

    var body: some View {
        if targets.count == 1, let only = targets.first {
            Button("Compare\u{2026}") { open(only.target) }
                .primaryActionStyle()
        } else {
            Menu("Compare\u{2026}") {
                ForEach(targets, id: \.target) { entry in
                    Button(showsProfiles ? "\(entry.name) in \(entry.target.profile)" : entry.name) { open(entry.target) }
                }
            }
            .pillMenuStyle(prominent: true)
            .fixedSize()
            .help("Choose the environment to compare")
        }
    }

    private func open(_ target: CompareTarget) {
        app.present(.compareEnvironment(profile: target.profile, key: target.key))
    }
}

extension SyncItems.Part {
    var screenTitle: String {
        switch self {
        case .chats: Screen.chats.title
        case .tasks: Screen.tasks.title
        case .environments: Screen.environments.title
        }
    }

    var symbol: String {
        switch self {
        case .chats: Screen.chats.systemImage
        case .tasks: Screen.tasks.systemImage
        case .environments: Screen.environments.systemImage
        }
    }

    /// `Chats`, `Scheduled tasks`, `Environments`, to start a sentence.
    var capitalizedPlural: String {
        plural.prefix(1).uppercased() + plural.dropFirst()
    }

    var loadingText: String {
        "Reading \(plural)…"
    }

    var pageHelp: String {
        switch self {
        case .chats: "Chats of the accounts that sync together"
        case .tasks: "The task and its schedule travel. Runs and approved permissions stay with each account"
        case .environments: "Model and effort belong to the place, not to the environment, and stay per account"
        }
    }
}
