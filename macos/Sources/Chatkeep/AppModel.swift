import AppKit
import ChatkeepKit
import Observation
import SwiftUI

/// Every action that changes data. Each one opens a sheet: fill in, preview, then apply.
enum Action {
    case move(Project?, to: URL? = nil)
    case copy(Project?, to: URL? = nil)
    case remove(Project, chat: Chat? = nil)
    case split(Project)
    case combine(into: Project?, sources: [String] = [])
    case export(Project)
    case importArchive(file: URL?, into: URL? = nil)
    case saveUnsaved(Project, to: URL? = nil)
    case reindex(Project?)
    case clearCursorIndex
    case clearClaudeIndex
    case pruneAccounts
    case runQueue
    case retryQueue([String])
    case removeFromQueue([String])
    case clearQueue
    case copyAccountChats(from: Account?)
    case syncNow(profile: String?)
    case decideSync(profile: String)
    /// The deleted items of one kind, from the Chats, Scheduled Tasks or Environments screen.
    case decideSyncItems(profile: String, part: SyncItems.Part)
    /// The versions of one environment that differs between accounts, side by side.
    case compareEnvironment(profile: String, key: String)
    case restoreEnvironments
    case editSyncProfile(name: String?, adding: Bool)
    /// Take one account (`account/organization`) out of a sync profile, or remove the whole
    /// profile when `member` is `nil`.
    case removeFromSyncProfile(name: String, member: String?)
    /// Add a connector to Chatkeep; a name and address to start with, from a connector of
    /// Claude accounts.
    case addGatewayConnector(name: String = "", url: String = "")
    case gatewaySignIn(GatewayConnector)
    case gatewayKey(GatewayConnector)
    case gatewaySignOut(GatewayConnector)
    case gatewayTools(GatewayConnector)
    case renameGatewayConnector(GatewayConnector)
    case removeGatewayConnector(GatewayConnector)
    /// The gateway's own address, for Claude Code, Cursor and other apps.
    case turnOnGatewayAddress
    case turnOffGatewayAddress
    case newGatewayAddress
    case gatewayAddressPort(current: Int)
    /// Every request that reached the address. Only Clear Log in it changes data.
    case gatewayTraffic
    case makePluginLocal(Plugin)
    case removeLocalPlugin(Plugin)
}

/// One open action sheet. A new id per opening, so the sheet starts fresh every time.
struct PresentedAction: Identifiable {
    let id = UUID()
    let action: Action
}

/// The result of a read the window shows, loaded off the main thread and stoppable.
@Observable
final class Loadable<Value> {
    private(set) var value: Value?
    var error: ChatkeepError?
    private(set) var isLoading = false
    private var task: Task<Void, Never>?

    // Swift 6.3 (Xcode 26.6) crashes while optimizing the implicit deinit of this generic
    // main-actor class in a release build. Writing one out avoids it.
    deinit {}

    var hasLoaded: Bool { value != nil }

    /// Runs `command` and keeps what `transform` makes of the answer; `nil` counts as an error.
    /// `loaded` gets the value once it is kept.
    func load<Payload>(
        _ command: Command<Payload>,
        with runner: ChatkeepRunner,
        _ transform: @escaping (Response<Payload>) -> Value?,
        loaded: @escaping (Value) -> Void = { _ in }
    ) {
        task?.cancel()
        isLoading = true
        error = nil
        task = Task {
            do throws(ChatkeepError) {
                let response = try await runner.run(command)
                guard !Task.isCancelled else { return }
                if let kept = transform(response) {
                    value = kept
                    loaded(kept)
                } else {
                    error = ChatkeepError(kind: .unreadableOutput, message: "The chatkeep tool gave no result for \(response.command).")
                }
            } catch {
                guard !Task.isCancelled else { return }
                if error.kind != .cancelled { self.error = error }
            }
            isLoading = false
        }
    }

    /// Stops a read. A write keeps running in the tool; only its answer is no longer shown.
    func stop() {
        task?.cancel()
        task = nil
        isLoading = false
    }

    func clear() {
        stop()
        value = nil
        error = nil
    }
}

/// A folder or file dropped somewhere it can mean more than one thing.
struct DropChoice: Identifiable {
    let id = UUID()
    let url: URL
    let project: Project
}

@Observable
final class AppModel {
    let runner: ChatkeepRunner
    var screen: Screen = .projects
    var presented: PresentedAction?
    var dropChoice: DropChoice?
    /// Goes up each time Find is chosen; the page with a search field then puts the cursor in it.
    var searchRequests = 0
    /// A message for the whole window, such as a drop that matched nothing.
    var notice: ChatkeepError?

    let projects: ProjectsModel
    let queue: QueueModel
    let history: HistoryModel
    let stats: StatsModel
    let accounts: AccountsModel
    /// The chats, scheduled tasks and environments of the sync profiles: one read for three
    /// screens and their badges.
    let syncItems: SyncItemsModel
    let connectors: ConnectorsModel
    let activity: ActivityModel
    let maintenance: MaintenanceModel

    init(runner: ChatkeepRunner) {
        self.runner = runner
        projects = ProjectsModel(runner: runner)
        queue = QueueModel(runner: runner)
        history = HistoryModel(runner: runner)
        stats = StatsModel(runner: runner)
        accounts = AccountsModel(runner: runner)
        syncItems = SyncItemsModel(runner: runner)
        connectors = ConnectorsModel(runner: runner)
        connectors.accountsModel = accounts
        // Every list that knows accounts feeds the one set the account labels come from.
        let known = KnownMembers()
        let (accounts, syncItems, connectors) = (accounts, syncItems, connectors)
        known.register { accounts.accounts.map(\.member) }
        known.register { accounts.profileList.flatMap(\.accounts).map(\.member) }
        known.register { syncItems.profiles.flatMap(\.accounts) }
        known.register { (connectors.connectorList.value?.accounts ?? []).map(\.member) }
        known.register { (connectors.pluginList.value?.accounts ?? []).map(\.member) }
        known.register { connectors.todo.accounts.map(\.member) }
        known.registerOrganizationNames {
            AccountIdentity.organizationNames(accounts.accounts.map { ($0.organization, $0.organizationName) })
        }
        known.registerOrganizationNames {
            AccountIdentity.organizationNames(accounts.profileList.flatMap(\.accounts).map { ($0.organization, $0.organizationName) })
        }
        known.registerOrganizationNames {
            let rows = (connectors.connectorList.value?.accounts ?? []) + (connectors.pluginList.value?.accounts ?? [])
            return AccountIdentity.organizationNames(rows.map { ($0.organization, $0.organizationName) })
        }
        accounts.knownMembers = known
        activity = ActivityModel(runner: runner)
        maintenance = MaintenanceModel(runner: runner)
        // `-startScreen chats` on the command line opens the window on that screen.
        if let name = UserDefaults.standard.string(forKey: "startScreen"),
           let start = Screen.allCases.first(where: { "\($0)" == name }) {
            screen = start
        }
    }

    /// What the badges in the sidebar count.
    var sidebarCounts: SidebarCounts {
        SidebarCounts(queue: queue.pendingCount, items: syncItems.items.value, todoSteps: connectors.todo.count)
    }

    /// Reads what the badges count, also for screens that were not opened yet.
    func loadBadges() {
        queue.load()
        accounts.loadPending()
        syncItems.load()
        connectors.loadTodo()
    }

    func present(_ action: Action) {
        presented = PresentedAction(action: action)
    }

    /// After a write: read again what it may have changed. Screens not opened yet load when shown.
    func dataChanged() {
        projects.reload()
        queue.load()
        if history.list.hasLoaded { history.load() }
        if accounts.list.hasLoaded { accounts.loadAll() } else { accounts.loadPending() }
        syncItems.load()
        if connectors.hasLoaded { connectors.loadAll() } else { connectors.loadTodo() }
        if activity.log.hasLoaded { activity.load() }
        if maintenance.cursorIndex.hasLoaded || maintenance.claudeIndex.hasLoaded { maintenance.load() }
    }

    // MARK: - Drag and drop

    /// Files and folders dropped on the window. A `.chatkeep` archive opens the import; a folder
    /// shows the project kept for it.
    @discardableResult
    func open(_ urls: [URL]) -> Bool {
        if let archive = urls.first(where: Self.isArchive) {
            present(.importArchive(file: archive))
            return true
        }
        guard let folder = urls.first(where: Self.isFolder) else { return false }
        screen = .projects
        if !projects.reveal(folder: folder) {
            notice = ChatkeepError(
                kind: .failed,
                message: "No chats are kept for \(Format.path(folder.path(percentEncoded: false))).",
                hint: "Drop the folder on a project instead to move or copy that project's chats there."
            )
        }
        return true
    }

    /// A folder or archive dropped on one project.
    func drop(_ urls: [URL], on project: Project) -> Bool {
        guard project.tool.isKnown else { return false }
        if let archive = urls.first(where: Self.isArchive) {
            present(.importArchive(file: archive, into: project.path.map { URL(filePath: $0, directoryHint: .isDirectory) }))
            return true
        }
        guard let folder = urls.first(where: Self.isFolder) else { return false }
        dropChoice = DropChoice(url: folder, project: project)
        return true
    }

    static func isArchive(_ url: URL) -> Bool {
        url.pathExtension.lowercased() == "chatkeep"
    }

    static func isFolder(_ url: URL) -> Bool {
        (try? url.resourceValues(forKeys: [.isDirectoryKey]).isDirectory) == true
    }
}
