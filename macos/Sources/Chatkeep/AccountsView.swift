import ChatkeepKit
import SwiftUI

@Observable
final class AccountsModel {
    let runner: ChatkeepRunner
    var selection: Account.ID?
    let list = Loadable<AccountList>()
    let profiles = Loadable<SyncProfiles>()
    let auto = Loadable<AutoSyncStatus>()
    /// What waits for a decision: items one account deleted while another still lists them, and
    /// environments that differ between accounts. Read for the sidebar badge too, so before this
    /// page is opened.
    let pending = Loadable<SyncPending>()
    private(set) var isSwitchingAuto = false
    /// The account whose name is being edited. Kept here so the menu bar can start it as well
    /// as the page.
    var renaming: Account?
    var actionError: ChatkeepError?

    init(runner: ChatkeepRunner) {
        self.runner = runner
    }

    func loadAll() {
        loadList()
        profiles.load(CLI.syncProfiles(), with: runner) { $0.data }
        loadAuto()
        loadPending()
    }

    /// The accounts and what the Claude app has open, read again so the Claude App column and the
    /// To Do cards follow the app.
    func loadList() {
        list.load(CLI.accounts(), with: runner) { $0.data }
    }

    /// What the Claude app has open; `nil` until the list is read, and from an older tool.
    var app: AccountList.App? { list.value?.app }

    func loadPending() {
        pending.load(CLI.syncPending(), with: runner) { $0.data }
    }

    /// Every decision that waits, over every profile.
    var pendingCount: Int { pending.value?.count ?? 0 }

    /// What waits in one profile.
    func pendingProfile(_ profile: String) -> SyncPending.Profile? {
        pending.value?.profiles.first { $0.name == profile }
    }

    /// The deleted items that wait for a decision in one profile.
    func pending(in profile: String) -> [SyncPending.Chat] {
        pendingProfile(profile)?.chats ?? []
    }

    /// How many decisions wait in one profile: deleted items and environments that differ.
    func waitingCount(in profile: String) -> Int {
        pendingProfile(profile)?.count ?? 0
    }

    /// What waits in one profile, in words: `2 chats and 1 environment`.
    func waitingWords(in profile: String) -> String {
        SyncPending.counted(pending(in: profile), conflicts: pendingProfile(profile)?.conflicts ?? [])
    }

    /// Why what waits in a profile could not be read, if so.
    func pendingError(in profile: String) -> String? {
        pendingProfile(profile)?.error
    }

    /// The profiles whose waiting items could not be read, with why.
    var unreadProfiles: [(name: String, error: String)] {
        (pending.value?.profiles ?? []).compactMap { profile in profile.error.map { (profile.name, $0) } }
    }

    /// Every deleted item that waits, over every profile.
    var allPending: [SyncPending.Chat] {
        (pending.value?.profiles ?? []).flatMap(\.chats)
    }

    /// Every environment that differs between accounts, over every profile.
    var allConflicts: [SyncPending.Conflict] {
        (pending.value?.profiles ?? []).flatMap(\.conflicts)
    }

    /// What waits for the desktop app over every profile, as sentences. No one decides on these.
    var waitingForApp: [String] {
        SyncPending.waitingSentences((pending.value?.profiles ?? []).flatMap(\.waiting))
    }

    /// The profiles where something waits, in the order the tool lists them.
    var profilesWithPending: [String] {
        (pending.value?.profiles ?? []).filter { $0.count > 0 }.map(\.name)
    }

    func loadAuto() {
        auto.load(CLI.syncAutoStatus(), with: runner) { $0.data }
    }

    var accounts: [Account] { list.value?.accounts ?? [] }
    var selectedAccount: Account? { accounts.first { $0.id == selection } }
    var profileList: [SyncProfiles.Profile] { profiles.value?.profiles ?? [] }

    /// The profiles an account syncs in.
    func profileNames(for member: String) -> [String] {
        profiles.value?.names(containing: member) ?? []
    }

    /// Every `account/organization` any loaded list knows, set up by `AppModel`: the one set
    /// every screen numbers organizations from.
    var knownMembers = KnownMembers()

    /// The best name for an `account/organization` value, as the accounts list shows it, with
    /// the organization in words where one account has several: the label every screen shows.
    func label(for member: String?) -> String {
        guard let member else { return "" }
        let base: String
        if let account = accounts.first(where: { $0.member == member }) {
            base = account.label
        } else {
            // The accounts list loads with this page; the profiles know the same names.
            let members = profileList.flatMap(\.accounts)
            base = members.first { $0.member == member }?.label ?? Format.shortID(member)
        }
        return knownMembers.labels.label(base, member: member)
    }

    /// Several accounts in a sentence: `Work`, `Work and Personal`.
    func labels(for members: [String]) -> String {
        members.map { label(for: $0) }.formatted(.list(type: .and))
    }

    /// Several accounts in a sentence, two by name and the rest counted: `Work, Acme team and
    /// 4 more`.
    func shortLabels(for members: [String]) -> String {
        NameList.sentence(members.map { label(for: $0) })
    }

    // MARK: - Why an action cannot run now, for its tooltip; `nil` when it can

    var nameProblem: String? {
        selectedAccount == nil ? "Select an account in the list first." : nil
    }

    /// Name Account and Show Chat List in Finder in the menu bar: they act on the account
    /// selected on the Accounts screen.
    func menuAccountProblem(screen: Screen) -> String? {
        screen == .accounts ? nameProblem : "Open Accounts and select an account first."
    }

    var copyChatsProblem: String? {
        list.hasLoaded && accounts.count < 2 ? "Copying chats needs a second account." : nil
    }

    /// Copy Chats for the account selected in the list.
    var selectedCopyChatsProblem: String? {
        copyChatsProblem ?? nameProblem
    }

    var newProfileProblem: String? {
        list.hasLoaded && accounts.count < 2 ? "A sync profile needs at least two accounts." : nil
    }

    var syncNowProblem: String? {
        guard let profiles = profiles.value else { return "Reading the sync profiles…" }
        return profiles.profiles.isEmpty ? "Make a sync profile first." : nil
    }

    func addAccountsProblem(_ profile: SyncProfiles.Profile) -> String? {
        let inProfile = Set(profile.accounts.map(\.member))
        return accounts.allSatisfy { inProfile.contains($0.member) } ? "Every account is already in this profile." : nil
    }

    func decideProblem(_ profile: String) -> String? {
        waitingCount(in: profile) == 0 ? "Nothing waits for a decision in this profile." : nil
    }

    // MARK: - Writes without a preview

    /// `claude sync auto on` or `off`: it writes without a preview, as at a terminal.
    func setAuto(_ on: Bool) {
        isSwitchingAuto = true
        Task {
            do throws(ChatkeepError) {
                let response = try await runner.run(CLI.autoSync(on: on))
                if let report = response.data {
                    if !report.report.warnings.isEmpty {
                        actionError = ChatkeepError(kind: .failed, message: report.report.warnings.joined(separator: "\n"))
                    }
                }
            } catch {
                actionError = error
            }
            isSwitchingAuto = false
            loadAuto()
        }
    }

    func startRenaming(_ account: Account) {
        renaming = account
    }

    /// `claude accounts name`: an empty name removes the name.
    func rename(_ account: Account, to name: String) {
        let command = name.trimmedOrNil.map { CLI.nameAccount(account.account, name: $0) }
            ?? CLI.clearAccountName(account.account)
        Task {
            do throws(ChatkeepError) {
                _ = try await runner.run(command)
            } catch {
                actionError = error
            }
            loadAll()
        }
    }
}

struct AccountsView: View {
    @Bindable var model: AccountsModel
    @Environment(AppModel.self) private var app

    private static let profilesHelp = "Accounts in one profile get the same chats, scheduled tasks and environments"

    var body: some View {
        content
            .safeAreaInset(edge: .top, spacing: 0) { banners }
            .toolbar { toolbar }
            .sheet(item: $model.renaming) { account in
                NameAccountSheet(model: model, account: account)
            }
            .task {
                if !model.list.hasLoaded { model.loadAll() }
            }
    }

    @ViewBuilder
    private var content: some View {
        if model.list.isLoading, model.accounts.isEmpty {
            LoadingView(text: "Reading accounts…")
        } else if model.list.hasLoaded, model.accounts.isEmpty {
            ContentUnavailableView {
                Label("No accounts", systemImage: "person.2")
            } description: {
                Text("The Claude app has not signed in on this Mac yet. Sign in there, then come back.")
            } actions: {
                Button("Refresh") { model.loadAll() }
                    .secondaryActionStyle()
            }
        } else {
            VStack(spacing: 0) {
                accountsTable
                    .frame(height: tableHeight)
                    .tableSection()
                ScrollView {
                    profilesSection
                        .padding(.horizontal, 16)
                        .padding(.vertical, 16)
                }
            }
        }
    }

    /// Room for every account, up to a point; the table scrolls beyond that.
    private var tableHeight: CGFloat {
        let rows = CGFloat(max(model.accounts.count, 1))
        return min(34 + rows * 28, 280)
    }

    // MARK: - Banners

    @ViewBuilder
    private var banners: some View {
        let unread = model.unreadProfiles
        let waiting = model.waitingForApp
        let isOff = model.auto.value?.state == .off && !model.profileList.isEmpty
        let error = model.actionError ?? model.list.error ?? model.profiles.error ?? model.pending.error
        if error != nil || !unread.isEmpty || isOff || model.pendingCount > 0 || !waiting.isEmpty {
            BannerStack {
                if let error {
                    ErrorNotice(error: error, retryTitle: "Refresh", retry: { model.loadAll() }) {
                        model.actionError = nil
                        model.list.error = nil
                        model.profiles.error = nil
                        model.pending.error = nil
                    }
                }
                ForEach(unread, id: \.name) { profile in
                    NoticeBanner(kind: .error, title: "\(profile.name) could not be read", text: profile.error)
                }
                if isOff {
                    NoticeBanner(
                        kind: .wait,
                        title: "Background sync is off",
                        text: "Nothing syncs on its own. Choose Sync now when you want the accounts made equal."
                    )
                }
                if model.pendingCount > 0 {
                    PendingDecisionsBanner(model: model)
                }
                if !waiting.isEmpty {
                    WaitingForAppBanner(sentences: waiting)
                }
            }
        }
    }

    // MARK: - Accounts

    /// The tooltip of an account's label: the person's name when the account has no name of its
    /// own, then its chats and its id.
    private static func accountHelp(_ account: Account) -> String {
        let named = account.name?.trimmingCharacters(in: .whitespaces).isEmpty == false
        let person = named ? nil : account.fullName.map { "\($0). " }
        return "\(person ?? "")\(Format.count(account.chats)) chats, \(Format.count(account.onDisk)) of them on this Mac. Account ID: \(account.member)"
    }

    private var accountsTable: some View {
        Table(model.accounts, selection: $model.selection) {
            TableColumn("Account") { account in
                HStack(spacing: 6) {
                    Image(systemName: "person.crop.circle")
                        .foregroundStyle(account.signedIn ? Theme.accent : .secondary)
                        .accessibilityHidden(true)
                    Text(model.label(for: account.member))
                }
                .help(Self.accountHelp(account))
            }
            .width(min: 140, ideal: 200)
            TableColumn("E-mail") { account in
                Text(account.email ?? "Unknown").foregroundStyle(account.email == nil ? .tertiary : .secondary)
            }
            .width(min: 140, ideal: 200)
            TableColumn("Syncs in") { account in
                let names = model.profileNames(for: account.member)
                if names.isEmpty {
                    Text("No profile").foregroundStyle(.tertiary)
                } else {
                    Text(names.joined(separator: ", ")).lineLimit(1).help(names.joined(separator: ", "))
                }
            }
            .width(min: 110, ideal: 170)
            TableColumn("Claude app") { account in
                let presence = ClaudeAppPresence.of(account, app: model.app)
                if presence.isHighlighted {
                    Pill(text: presence.text, color: .accentColor)
                        .help(presence.help)
                } else {
                    Text(presence.text)
                        .foregroundStyle(.secondary)
                        .help(presence.help)
                }
            }
            .width(min: 90, ideal: 130)
        }
        .sectionTableStyle()
        .contextMenu(forSelectionType: Account.ID.self) { ids in
            if let account = model.accounts.first(where: { ids.contains($0.id) }) {
                Button("Name…") { model.startRenaming(account) }
                Button(MenuTitle.make("Copy chats to another account…", unavailable: model.copyChatsProblem)) {
                    app.present(.copyAccountChats(from: account))
                }
                .disabled(model.copyChatsProblem != nil)
                Divider()
                Button("Copy account ID") { Reveal.copy(account.member) }
                Button("Show chat list in Finder") { Reveal.inFinder(account.dir) }
            }
        }
    }

    // MARK: - Sync profiles

    private var profilesSection: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack(spacing: 6) {
                Text("Sync profiles").font(.headline)
                HelpTip(text: Self.profilesHelp)
                Spacer()
                AutoSyncToggle(model: model)
                    .padding(.trailing, 8)
                Button("New profile…") { app.present(.editSyncProfile(name: nil, adding: false)) }
                    .secondaryActionStyle()
                    .disabled(model.newProfileProblem != nil)
                    .help(model.newProfileProblem ?? "Choose accounts that should share their chats, scheduled tasks and environments")
            }
            let profiles = model.profileList
            if !profiles.isEmpty {
                LazyVGrid(columns: [GridItem(.adaptive(minimum: 340), spacing: 16, alignment: .top)], alignment: .leading, spacing: 16) {
                    ForEach(profiles) { profile in
                        ProfileCard(model: model, profile: profile)
                    }
                }
            } else if model.profiles.isLoading || !model.profiles.hasLoaded {
                InlineProgress(text: "Reading sync profiles…")
            } else if model.accounts.count < 2 {
                EmptyCard(
                    title: "Sync needs two accounts",
                    systemImage: "person.2",
                    text: "Sign in to a second account in the Claude app, or switch to another organization once. It then shows up here."
                ) {
                    Button("Refresh") { model.loadAll() }
                        .secondaryActionStyle()
                }
            } else {
                EmptyCard(
                    title: "No sync profile",
                    systemImage: "person.2",
                    text: "Put accounts in a profile and they get the same chats, scheduled tasks and environments."
                ) {
                    Button("New profile…") { app.present(.editSyncProfile(name: nil, adding: false)) }
                        .primaryActionStyle()
                }
            }
        }
    }

    // MARK: - Toolbar

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            ToolbarIconButton("Name", systemImage: "pencil", problem: model.nameProblem) {
                if let account = model.selectedAccount { model.startRenaming(account) }
            }
            ToolbarIconButton("Copy chats", systemImage: "doc.on.doc", problem: model.selectedCopyChatsProblem) {
                app.present(.copyAccountChats(from: model.selectedAccount))
            }
            ToolbarIconButton("Refresh", systemImage: "arrow.clockwise") { model.loadAll() }
        }
        ToolbarGap()
        ToolbarItem(placement: .primaryAction) {
            SyncNowToolbarButton(problem: model.syncNowProblem) { app.present(.syncNow(profile: nil)) }
        }
    }
}

/// One sync profile: its accounts, and what can be done with it.
struct ProfileCard: View {
    let model: AccountsModel
    let profile: SyncProfiles.Profile
    @Environment(AppModel.self) private var app

    var body: some View {
        VStack(spacing: 0) {
            header
                .padding(.horizontal, 12)
                .padding(.vertical, 10)
            if !profile.accounts.isEmpty {
                Divider()
                WrappingLayout(spacing: 6) {
                    ForEach(profile.accounts) { member in
                        MemberChip(member: member, label: model.label(for: member.member), profile: profile.name, removeProblem: profile.removeMemberProblem) {
                            app.present(.removeFromSyncProfile(name: profile.name, member: member.member))
                        }
                    }
                }
                .padding(.horizontal, 12)
                .padding(.top, 10)
                .padding(.bottom, 12)
            }
        }
        .sectionCard()
    }

    private var header: some View {
        HStack(spacing: 10) {
            Text(profile.name).font(.headline)
            Text(profile.accounts.count == 1 ? "1 account" : "\(profile.accounts.count) accounts")
                .foregroundStyle(.secondary)
            let waiting = model.waitingCount(in: profile.name)
            if let problem = model.pendingError(in: profile.name) {
                Pill(text: "Not read", color: Theme.failure, systemImage: "exclamationmark.octagon.fill")
                    .help(problem)
            } else if waiting > 0 {
                Pill(text: "\(waiting) to decide", color: Theme.warning, systemImage: "exclamationmark.triangle.fill")
                    .help("\(model.waitingWords(in: profile.name)) \(waiting == 1 ? "needs" : "need") your decision")
            }
            Spacer(minLength: 0)
            let adding = model.addAccountsProblem(profile)
            Button("Add accounts…") { app.present(.editSyncProfile(name: profile.name, adding: true)) }
                .secondaryActionStyle()
                .disabled(adding != nil)
                .help(adding ?? "Let more accounts share their chats, scheduled tasks and environments with \(profile.name)")
            Menu("More") {
                Button("Sync now…") { app.present(.syncNow(profile: profile.name)) }
                let decide = model.decideProblem(profile.name)
                Button(MenuTitle.make("Decide…", unavailable: decide)) { app.present(.decideSync(profile: profile.name)) }
                    .disabled(decide != nil)
                Divider()
                Button("Choose accounts again…") { app.present(.editSyncProfile(name: profile.name, adding: false)) }
                Button("Remove profile…", role: .destructive) {
                    app.present(.removeFromSyncProfile(name: profile.name, member: nil))
                }
            }
            .pillMenuStyle()
            .fixedSize()
            .help("Sync, decide, choose the accounts again or remove \(profile.name)")
        }
        .controlSize(.small)
    }
}

/// One account of a sync profile as a chip: its name, and a small button that takes it out of
/// the profile after a preview. The e-mail address is in the tooltip. A profile keeps at least
/// two accounts, so the button is switched off, with the reason, when only two are left.
struct MemberChip: View {
    let member: SyncProfiles.Member
    /// Its name as every screen shows it.
    let label: String
    let profile: String
    /// Why the account cannot be taken out; `nil` when it can.
    let removeProblem: String?
    let remove: () -> Void
    @Environment(\.sectionDepth) private var depth

    var body: some View {
        HStack(spacing: 5) {
            Image(systemName: "person.crop.circle")
                .foregroundStyle(member.signedIn ? Theme.accent : .secondary)
                .accessibilityHidden(true)
            Text(label)
                .lineLimit(1)
            Button("Remove \(label) from \(profile)", systemImage: "xmark", action: remove)
                .labelStyle(.iconOnly)
                .buttonStyle(.borderless)
                .imageScale(.small)
                .foregroundStyle(.secondary)
                .disabled(removeProblem != nil)
                .help(removeProblem ?? "Remove \(label) from \(profile)")
                .accessibilityHint(removeProblem ?? "")
        }
        .padding(.leading, 9)
        .padding(.trailing, 7)
        .frame(height: 26)
        .background(Theme.surface(depth: depth + 1), in: Capsule())
        .help(AccountIdentity.tooltip(name: member.name, fullName: member.fullName, email: member.email))
        .accessibilityElement(children: .contain)
        .accessibilityLabel(member.email.map { "\(label), \($0)" } ?? label)
    }
}

/// The background sync, switched with `claude sync auto on` and `off`: a plain small switch in
/// the header of the sync profiles.
struct AutoSyncToggle: View {
    let model: AccountsModel

    var body: some View {
        let status = model.auto.value
        HStack(spacing: 8) {
            // The switch alone cannot tell stopped from off, so the state is in the words.
            Text(title(status))
                .foregroundStyle(status?.state == .stopped ? AnyShapeStyle(Theme.warning) : AnyShapeStyle(.secondary))
            Toggle("Background sync", isOn: Binding(
                get: { status?.state == .on },
                set: { model.setAuto($0) }
            ))
            .toggleStyle(.switch)
            .controlSize(.mini)
            .labelsHidden()
            .accessibilityValue(state(status))
        }
        .disabled(status == nil || model.isSwitchingAuto)
        .help(problem(status) ?? help(status))
        .fixedSize()
    }

    /// Why the switch cannot be used now, for its tooltip; `nil` when it can.
    private func problem(_ status: AutoSyncStatus?) -> String? {
        if model.isSwitchingAuto { return "Switching background sync…" }
        if status == nil { return model.auto.error == nil ? "Reading whether background sync is on…" : "Whether background sync is on could not be read. Choose Refresh to try again." }
        return nil
    }

    /// The label next to the switch: `Background sync on`, `stopped` or `off`, as on the main
    /// branch's Accounts page.
    private func title(_ status: AutoSyncStatus?) -> String {
        switch status?.state {
        case .on: "Background sync on"
        case .stopped: "Background sync stopped"
        case .off, nil: "Background sync off"
        case .unknown: "Background sync"
        }
    }

    /// The state in words, for VoiceOver.
    private func state(_ status: AutoSyncStatus?) -> String {
        switch status?.state {
        case .on: "On"
        case .stopped: "Stopped"
        case .off: "Off"
        case nil: "Reading"
        case .unknown(let raw): raw
        }
    }

    private func help(_ status: AutoSyncStatus?) -> String {
        switch status?.state {
        case .on: "Syncs the profiles whenever a chat list, task list or saved environment changes, from login on. Switch off to stop it."
        case .stopped: "Set up, but not running right now. Switch it on to start it again."
        case .off, nil: "Switch on to sync the profiles whenever a chat list, task list or saved environment changes, from login on."
        case .unknown: "This version of the app does not know this state. Switch on or off to set it."
        }
    }
}

/// What waits for a decision over every profile, and the way to decide: items deleted in one
/// account and still listed in another, and environments that differ between accounts. Nothing
/// changes before that.
struct PendingDecisionsBanner: View {
    var model: AccountsModel
    @Environment(AppModel.self) private var app

    var body: some View {
        let count = model.pendingCount
        let profiles = model.profilesWithPending
        NoticeBanner(
            kind: .decide,
            title: "\(SyncPending.counted(model.allPending, conflicts: model.allConflicts)) \(count == 1 ? "needs" : "need") your decision",
            text: explanation
        ) {
            if profiles.count == 1, let profile = profiles.first {
                Button("Decide…") { app.present(.decideSync(profile: profile)) }
                    .primaryActionStyle()
            } else {
                Menu("Decide…") {
                    ForEach(profiles, id: \.self) { profile in
                        Button("\(profile) (\(model.waitingCount(in: profile)))") {
                            app.present(.decideSync(profile: profile))
                        }
                    }
                }
                .pillMenuStyle(prominent: true)
                .fixedSize()
                .help("Choose the profile to decide for")
            }
        }
    }

    /// Why they wait: deleted in one account, different in each account, or some of both.
    private var explanation: String {
        let deleted = model.allPending.count
        let differing = model.allConflicts.count
        if differing == 0 {
            let them = deleted == 1 ? "it" : "them"
            return "You deleted \(them) in one account, but another account still lists \(them). Nothing is removed until you choose."
        }
        if deleted == 0 {
            return "Each account has its own version of \(differing == 1 ? "it" : "them"). Nothing changes until you choose."
        }
        return "Some you deleted in one account while another account still lists them, and some differ between accounts. Nothing changes until you choose."
    }
}

/// Changes that are ready and wait for the Claude app: it has their list open and would write its
/// own copy back. There is nothing to decide, so it has no button.
struct WaitingForAppBanner: View {
    let sentences: [String]

    var body: some View {
        if let first = sentences.first {
            NoticeBanner(
                kind: .wait,
                title: "\(first).",
                text: sentences.dropFirst().map { "\($0)." }.joined(separator: "\n")
            )
        }
    }
}

/// `claude accounts name`: a centered sheet with the account's name in the title and one field.
/// An empty name removes the name.
struct NameAccountSheet: View {
    let model: AccountsModel
    let account: Account
    @State private var name: String
    @State private var saving = InFlight()
    @FocusState private var isFocused: Bool
    @Environment(\.dismiss) private var dismiss

    init(model: AccountsModel, account: Account) {
        self.model = model
        self.account = account
        _name = State(initialValue: account.name ?? "")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 6) {
                Text("Name \(model.label(for: account.member))").font(.title2.weight(.semibold))
                HelpTip(text: "The name shows instead of the e-mail address, here and in the chatkeep tool. Leave it empty to remove the name.")
            }
            TextField("Name", text: $name, prompt: Text(account.email ?? "Name"))
                .labelsHidden()
                .pillField()
                .focused($isFocused)
            GlassGroup(spacing: 8) {
                HStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Button("Cancel", role: .cancel) { dismiss() }
                        .secondaryActionStyle()
                        .keyboardShortcut(.cancelAction)
                    // Return in the field presses this button: the one way to save.
                    Button("Save", action: save)
                        .primaryActionStyle()
                        .keyboardShortcut(.defaultAction)
                        .disabled(saving.isRunning)
                        .help(name.trimmedOrNil == nil ? "Remove the name" : "Save the name")
                }
                .controlSize(.large)
            }
        }
        .padding(20)
        .frame(width: 420)
        .groundBackground()
        .onAppear { isFocused = true }
    }

    private func save() {
        guard saving.start() else { return }
        model.rename(account, to: name)
        dismiss()
    }
}
