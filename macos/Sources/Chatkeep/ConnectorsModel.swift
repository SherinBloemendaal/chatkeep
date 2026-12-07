import AppKit
import ChatkeepKit
import SwiftUI

/// What the Connectors, Plugins and To Do in Claude screens read. They share it: the to-do list
/// is worked out from the same accounts and from the gateway, and the sidebar counts its steps.
@Observable
final class ConnectorsModel {
    let runner: ChatkeepRunner
    var rowSelection: ConnectorRow.ID?
    var pluginSelection: Plugin.ID?
    let gatewayList = Loadable<GatewayList>()
    let connectorList = Loadable<ConnectorList>()
    let pluginList = Loadable<PluginList>()
    let connectorTodo = Loadable<TodoList>()
    let pluginTodo = Loadable<TodoList>()

    /// What the last refresh of this run said per connector key.
    private(set) var refreshed: [String: GatewayRefresh.Entry] = [:]
    private(set) var isRefreshing = false
    /// Whether a refresh of every connector ended in this run.
    private(set) var hasRefreshed = false
    var refreshError: ChatkeepError?
    /// A change made from the page itself (Switch On or Off) that failed.
    var actionError: ChatkeepError?
    /// Chatkeep was added to the Claude app in this run of the app.
    private(set) var installedThisRun = false
    /// The Claude app was seen quit after that.
    private(set) var quitSinceInstall = false
    var restartDismissed = false
    private var refreshTask: Task<Void, Never>?

    /// The gateway's own address and its background service. It holds the key, so it is kept in
    /// memory only and never logged.
    private(set) var address: GatewayAddressState?
    private(set) var isLoadingAddress = false
    /// Reading the address failed. Its key is never in it.
    var addressError: ChatkeepError?
    /// Starting the address again by itself, after an update, failed. Its key is never in it.
    var takeoverError: ChatkeepError?
    /// The page is starting the address again by itself.
    private(set) var isTakingOver = false
    /// Whether the page tried that in this run of the app; it never tries twice.
    private var triedTakeover = false
    private var addressTask: Task<Void, Never>?

    /// The app's own memory that Chatkeep was in the Claude app once, so a line that is gone
    /// later is told apart from one that was never added.
    private static let wasInstalledKey = "gatewayWasInstalled"

    init(runner: ChatkeepRunner) {
        self.runner = runner
    }

    /// Whether Connectors or Plugins was opened; the badges alone read only the to-do lists.
    var hasLoaded: Bool { connectorList.hasLoaded || pluginList.hasLoaded }

    func loadAll() {
        connectorList.load(CLI.connectors(), with: runner) { $0.data }
        pluginList.load(CLI.plugins(), with: runner) { $0.data }
        loadTodo()
        loadAddress()
    }

    // MARK: - The address

    /// Reads the address. When another version of chatkeep answers there, this one takes over,
    /// once per run of the app.
    func loadAddress() {
        addressTask?.cancel()
        isLoadingAddress = true
        addressTask = Task {
            do throws(ChatkeepError) {
                let response = try await runner.run(CLI.gatewayAddress())
                guard !Task.isCancelled else { return }
                if let state = response.data {
                    address = state
                    addressError = nil
                    takeOverIfAnotherVersion(state)
                } else {
                    addressError = ChatkeepError(kind: .unreadableOutput, message: "The chatkeep tool gave no result for \(response.command).")
                }
            } catch {
                guard !Task.isCancelled else { return }
                if error.kind != .cancelled { addressError = GatewayAddressKey.redact(error) }
            }
            isLoadingAddress = false
        }
    }

    private func takeOverIfAnotherVersion(_ state: GatewayAddressState) {
        guard GatewayAddressPart.takesOver(state, alreadyTried: triedTakeover) else { return }
        triedTakeover = true
        isTakingOver = true
        takeoverError = nil
        Task {
            do throws(ChatkeepError) {
                _ = try await runner.run(CLI.turnOnGatewayAddress().command(.apply))
            } catch {
                if error.kind != .cancelled { takeoverError = GatewayAddressKey.redact(error) }
            }
            isTakingOver = false
            loadAddress()
        }
    }

    /// After a change to the address: read it again, with everything else a write may change.
    func addressChanged(in app: AppModel) {
        app.dataChanged()
        if !hasLoaded { loadAddress() }
    }

    /// Why an action of the address cannot run now, for the page, its notices and the menu bar.
    func addressProblem(_ problem: (GatewayAddressState?, Bool) -> String?) -> String? {
        if address == nil, !isLoadingAddress {
            return addressError == nil ? "Open Connectors first." : "Chatkeep could not read the address."
        }
        return problem(address, isTakingOver)
    }

    func addressCopyProblem(_ problem: (GatewayAddressState?) -> String?) -> String? {
        addressProblem { state, _ in problem(state) }
    }

    func copyAddress() {
        if let url = GatewayAddressPart.copyableAddress(address) { Reveal.copy(url) }
    }

    func copyClaudeCodeCommand() {
        if let command = address?.claudeCodeCommand { Reveal.copy(command) }
    }

    func changePort(in app: AppModel) {
        app.present(.gatewayAddressPort(current: GatewayAddressPart.port(address)))
    }

    /// The steps left in Claude, also for the sidebar badge before the screens are opened. The
    /// gateway's list takes part: it removes steps and adds some.
    func loadTodo() {
        loadGateway()
        connectorTodo.load(CLI.connectorsTodo(), with: runner) { $0.data }
        pluginTodo.load(CLI.pluginsTodo(), with: runner) { $0.data }
    }

    /// Reads the gateway's list. It never contacts a server.
    func loadGateway() {
        gatewayList.load(CLI.gateway(), with: runner, { $0.data }) { list in
            if GatewayAppState.of(list.app, wasInstalled: true) == .ready {
                UserDefaults.standard.set(true, forKey: Self.wasInstalledKey)
            }
        }
    }

    /// Asks every connector that can be used for its tools, or only `key`, then reads the list
    /// again.
    func refreshGateway(only key: String? = nil) {
        refreshTask?.cancel()
        isRefreshing = true
        if key == nil { refreshError = nil }
        refreshTask = Task {
            do throws(ChatkeepError) {
                let response = try await runner.run(CLI.refreshGateway(key))
                guard !Task.isCancelled else { return }
                for entry in response.data?.connectors ?? [] {
                    refreshed[entry.key] = entry
                }
            } catch {
                guard !Task.isCancelled else { return }
                // With one key the tool fails the command with that connector's reason.
                if let key, let connector = gatewayConnector(key) {
                    refreshed[key] = GatewayRefresh.Entry(key: key, name: connector.name, ok: false, error: error.message, reason: error.reason)
                } else if error.kind != .cancelled {
                    refreshError = error
                }
            }
            isRefreshing = false
            if key == nil { hasRefreshed = true }
            loadGateway()
        }
    }

    var gateway: GatewayList? { gatewayList.value }
    var rows: [ConnectorRow] { ConnectorRow.rows(gateway: gateway, claude: connectorList.value) }
    var selectedRow: ConnectorRow? { rows.first { $0.id == rowSelection } }
    var plugins: [Plugin] { pluginList.value?.plugins ?? [] }
    var selectedPlugin: Plugin? { plugins.first { $0.id == pluginSelection } }

    func gatewayConnector(_ key: String) -> GatewayConnector? {
        gateway?.connectors.first { $0.key == key }
    }

    var appState: GatewayAppState? {
        gateway.map { GatewayAppState.of($0.app, wasInstalled: UserDefaults.standard.bool(forKey: Self.wasInstalledKey)) }
    }

    /// What is wrong with each connector now, by key.
    var troubles: [String: GatewayTrouble] {
        var troubles: [String: GatewayTrouble] = [:]
        for connector in gateway?.connectors ?? [] {
            troubles[connector.key] = GatewayTrouble.of(connector, refreshed: refreshed[connector.key])
        }
        return troubles
    }

    func trouble(of row: ConnectorRow) -> GatewayTrouble? {
        row.gateway.flatMap { GatewayTrouble.of($0, refreshed: refreshed[$0.key]) }
    }

    var notices: [GatewayNotice] {
        guard let gateway, let appState else { return [] }
        return GatewayNotice.notices(
            list: gateway,
            app: appState,
            troubles: troubles,
            showsRestart: GatewayNotice.showsRestart(
                installedThisRun: installedThisRun,
                dismissed: restartDismissed,
                quitSinceInstall: quitSinceInstall
            ),
            label: label(for:)
        )
    }

    /// After Chatkeep was added to the Claude app here.
    func noteInstalled() {
        UserDefaults.standard.set(true, forKey: Self.wasInstalledKey)
        installedThisRun = true
        restartDismissed = false
        // A read of the accounts follows; this is what is known until it lands.
        quitSinceInstall = ClaudeAppOpen.isQuit(accountsModel?.app)
    }

    /// What `claude accounts ls` says the Claude app does, read after an install: once it is
    /// quit, it loads Chatkeep when it starts again.
    func noteClaudeApp(_ app: AccountList.App?) {
        if installedThisRun, ClaudeAppOpen.isQuit(app) { quitSinceInstall = true }
    }

    /// Switch On or Off, at once: it asks nothing and can be undone the same way.
    func switchConnector(_ connector: GatewayConnector, in app: AppModel) {
        Task {
            do throws(ChatkeepError) {
                _ = try await runner.run(CLI.switchGatewayConnector(connector.key, on: !connector.enabled).command(.apply))
            } catch {
                actionError = error
            }
            app.dataChanged()
        }
    }

    var todo: TodoList {
        let connectors = GatewayTodo.adjust(
            connectorTodo.value ?? TodoList(),
            gateway: gateway,
            app: appState,
            signedIn: signedIn(_:)
        )
        return connectors.merging(pluginTodo.value ?? TodoList())
    }

    var isLoadingTodo: Bool { connectorTodo.isLoading || pluginTodo.isLoading || gatewayList.isLoading }
    var hasLoadedTodo: Bool { connectorTodo.hasLoaded && pluginTodo.hasLoaded }

    /// The accounts model, for the labels every screen shows.
    weak var accountsModel: AccountsModel?

    /// The name of an `account/organization`, with the organization in words where one account
    /// has several, as every screen shows it (`AccountLabels`).
    func label(for member: String) -> String {
        let accounts = connectorList.value?.accounts ?? pluginList.value?.accounts ?? []
        if let accountsModel {
            // The one set of known members, as on every other screen.
            if let base = accounts.first(where: { $0.member == member })?.label,
               !accountsModel.accounts.contains(where: { $0.member == member }) {
                return accountsModel.knownMembers.labels.label(base, member: member)
            }
            return accountsModel.label(for: member)
        }
        if let label = accounts.first(where: { $0.member == member })?.label { return label }
        let gatewayLabel = gateway?.connectors.lazy.flatMap(\.alsoInClaude).first { $0.member == member }?.label
        return gatewayLabel ?? Format.shortID(member)
    }

    /// Whether the Claude app is signed in with an account, as far as any list says.
    private func signedIn(_ member: String) -> Bool {
        if let account = connectorList.value?.accounts.first(where: { $0.member == member }) { return account.signedIn }
        return accountsModel?.accounts.first { $0.member == member }?.signedIn ?? false
    }

    /// Whether the tool found no `claude` command, so no plugin can be installed.
    var claudeCommandMissing: Bool {
        if let list = pluginList.value { return list.claudeCommand == nil }
        if let list = connectorList.value { return list.claudeCommand == nil }
        return false
    }

    private static let noCommand = "The claude command was not found. Install Claude Code, or open the Code tab of the Claude app once."
    private static let otherScreen = "Open Plugins first."

    // MARK: - Plugins: why an action cannot run, for a tooltip or a menu title; `nil` when it can

    func makeLocalProblem(for plugin: Plugin) -> String? {
        if claudeCommandMissing { return Self.noCommand }
        return plugin.canMakeLocal ? nil : (plugin.makeLocalBlocked ?? "This plugin cannot be made local.")
    }

    func removeLocalProblem(for plugin: Plugin) -> String? {
        if claudeCommandMissing { return Self.noCommand }
        return plugin.canRemoveLocal ? nil : (plugin.removeLocalBlocked ?? "This is not installed on this Mac.")
    }

    static func copyAddressProblem(for plugin: Plugin) -> String? {
        plugin.upstreamUrl == nil ? "It comes from no marketplace." : nil
    }

    /// Why Make Local cannot run on `screen` now.
    func makeLocalProblem(on screen: Screen) -> String? {
        guard screen == .plugins else { return Self.otherScreen }
        guard let plugin = selectedPlugin else { return "Select a plugin first." }
        return makeLocalProblem(for: plugin)
    }

    /// Why Make Local in the toolbar cannot run: as `makeLocalProblem(on:)`, and once a plugin is
    /// selected, saying that it cannot be made local.
    func makeLocalToolbarProblem(on screen: Screen) -> String? {
        guard screen == .plugins, selectedPlugin != nil else { return makeLocalProblem(on: screen) }
        guard let problem = makeLocalProblem(on: screen) else { return nil }
        let start = "This plugin cannot be made local."
        return problem.hasPrefix(start) ? problem : "\(start) \(problem)"
    }

    func removeLocalProblem(on screen: Screen) -> String? {
        guard screen == .plugins else { return Self.otherScreen }
        guard let plugin = selectedPlugin else { return "Select a plugin first." }
        return removeLocalProblem(for: plugin)
    }

    func copyNameProblem(on screen: Screen) -> String? {
        switch screen {
        case .connectors: selectedRow == nil ? "Select a connector first." : nil
        case .plugins: selectedPlugin == nil ? "Select a plugin first." : nil
        default: "Open Connectors or Plugins first."
        }
    }

    func copyAddressProblem(on screen: Screen) -> String? {
        switch screen {
        case .connectors:
            return ConnectorActions.copyAddressProblem(selectedRow)
        case .plugins:
            guard let plugin = selectedPlugin else { return "Select a plugin first." }
            return Self.copyAddressProblem(for: plugin)
        default:
            return "Open Connectors or Plugins first."
        }
    }

    func makeLocal(on screen: Screen, in app: AppModel) {
        guard makeLocalProblem(on: screen) == nil, let selectedPlugin else { return }
        app.present(.makePluginLocal(selectedPlugin))
    }

    func removeLocal(on screen: Screen, in app: AppModel) {
        guard removeLocalProblem(on: screen) == nil, let selectedPlugin else { return }
        app.present(.removeLocalPlugin(selectedPlugin))
    }

    /// The name and address of what is selected on `screen`, for the Copy items.
    func selectedName(on screen: Screen) -> String? {
        switch screen {
        case .connectors: selectedRow?.name
        case .plugins: selectedPlugin?.title
        default: nil
        }
    }

    func selectedAddress(on screen: Screen) -> String? {
        switch screen {
        case .connectors: ConnectorActions.copyableAddress(selectedRow)
        case .plugins: selectedPlugin?.upstreamUrl
        default: nil
        }
    }

    // MARK: - Connectors: the actions of a row, from the toolbar, the row's menu and the menu bar

    private static let connectorsScreen = "Open Connectors first."

    /// Add Connector, filled in with the selected connector of Claude accounts, if one is.
    func addConnector(in app: AppModel) {
        let prefill = ConnectorActions.addPrefill(selectedRow)
        app.present(.addGatewayConnector(name: prefill?.name ?? "", url: prefill?.url ?? ""))
    }

    func signIn(_ connector: GatewayConnector, in app: AppModel) {
        app.present(connector.auth == .key ? .gatewayKey(connector) : .gatewaySignIn(connector))
    }

    func install(in app: AppModel) {
        guard ConnectorActions.installProblem(appState) == nil else { return }
        app.present(.installGateway)
    }

    /// Why an action of the Connectors screen cannot run from the menu bar now.
    func menuProblem(on screen: Screen, _ problem: (ConnectorRow?) -> String?) -> String? {
        screen == .connectors ? problem(selectedRow) : Self.connectorsScreen
    }

    /// The button of a notice above the table.
    func perform(_ action: GatewayNotice.Action, in app: AppModel) {
        switch action {
        case .install:
            install(in: app)
        case .signIn(let key):
            if let connector = gatewayConnector(key) { signIn(connector, in: app) }
        case .tryNow(let key):
            refreshGateway(only: key)
        case .tryAgain:
            refreshGateway()
        case .chooseTools(let key):
            if let connector = gatewayConnector(key) { app.present(.gatewayTools(connector)) }
        case .showTodo:
            app.screen = .todo
        }
    }
}

/// The Connectors menu: the actions of the Connectors and Plugins screens.
struct ConnectorsMenu: Commands {
    let app: AppModel

    private var model: ConnectorsModel { app.connectors }

    var body: some Commands {
        CommandMenu("Connectors") {
            // The menu bar shows no tooltip for an item that is switched off, so the reason goes
            // in its title.
            let screen = app.screen
            let row = screen == .connectors ? model.selectedRow : nil
            let add = screen == .connectors ? ConnectorActions.addProblem(list: model.gateway) : "Open Connectors first."
            let signIn = model.menuProblem(on: screen) { ConnectorActions.signInProblem($0, list: model.gateway) }
            let signOut = model.menuProblem(on: screen, ConnectorActions.signOutProblem)
            let tools = model.menuProblem(on: screen, ConnectorActions.chooseToolsProblem)
            let change = model.menuProblem(on: screen, ConnectorActions.changeProblem)
            let install = ConnectorActions.installProblem(model.appState)
            Button(MenuTitle.make("Add Connector…", unavailable: add)) { model.addConnector(in: app) }
                .disabled(add != nil)
            Button(MenuTitle.make("\(ConnectorActions.signInTitle(row))…", unavailable: signIn)) {
                if let connector = row?.gateway { model.signIn(connector, in: app) }
            }
            .disabled(signIn != nil)
            Button(MenuTitle.make("Sign Out…", unavailable: signOut)) {
                if let connector = row?.gateway { app.present(.gatewaySignOut(connector)) }
            }
            .disabled(signOut != nil)
            Button(MenuTitle.make("Choose Tools…", unavailable: tools)) {
                if let connector = row?.gateway { app.present(.gatewayTools(connector)) }
            }
            .disabled(tools != nil)
            Button(MenuTitle.make(ConnectorActions.switchTitle(row), unavailable: change)) {
                if let connector = row?.gateway { model.switchConnector(connector, in: app) }
            }
            .disabled(change != nil)
            Button(MenuTitle.make("Rename…", unavailable: change)) {
                if let connector = row?.gateway { app.present(.renameGatewayConnector(connector)) }
            }
            .disabled(change != nil)
            Button(MenuTitle.make("Remove…", unavailable: change)) {
                if let connector = row?.gateway { app.present(.removeGatewayConnector(connector)) }
            }
            .disabled(change != nil)
            Button(MenuTitle.make("Add Chatkeep to Claude App…", unavailable: install)) { model.install(in: app) }
                .disabled(install != nil)
            Menu("Address") {
                let turnOn = model.addressProblem(GatewayAddressPart.turnOnProblem)
                let copy = model.addressCopyProblem(GatewayAddressPart.copyAddressProblem)
                let command = model.addressCopyProblem(GatewayAddressPart.copyCommandProblem)
                let new = model.addressProblem(GatewayAddressPart.newAddressProblem)
                let port = model.addressProblem(GatewayAddressPart.portProblem)
                let turnOff = model.addressProblem(GatewayAddressPart.turnOffProblem)
                Button(MenuTitle.make("Turn On Address…", unavailable: turnOn)) { app.present(.turnOnGatewayAddress) }
                    .disabled(turnOn != nil)
                Button(MenuTitle.make("Copy Address", unavailable: copy)) { model.copyAddress() }
                    .disabled(copy != nil)
                Button(MenuTitle.make("Copy Claude Code Command", unavailable: command)) { model.copyClaudeCodeCommand() }
                    .disabled(command != nil)
                Divider()
                Button(MenuTitle.make("New Address…", unavailable: new)) { app.present(.newGatewayAddress) }
                    .disabled(new != nil)
                Button(MenuTitle.make("Change Port…", unavailable: port)) { model.changePort(in: app) }
                    .disabled(port != nil)
                Button(MenuTitle.make("Turn Off Address…", unavailable: turnOff)) { app.present(.turnOffGatewayAddress) }
                    .disabled(turnOff != nil)
            }
            Divider()
            let make = model.makeLocalProblem(on: screen)
            let remove = model.removeLocalProblem(on: screen)
            Button(MenuTitle.make("Make Plugin Local…", unavailable: make)) { model.makeLocal(on: screen, in: app) }
                .disabled(make != nil)
            Button(MenuTitle.make("Remove Local Plugin…", unavailable: remove)) { model.removeLocal(on: screen, in: app) }
                .disabled(remove != nil)
            Divider()
            let name = model.copyNameProblem(on: screen)
            let address = model.copyAddressProblem(on: screen)
            Button(MenuTitle.make("Copy Name", unavailable: name)) {
                if let name = model.selectedName(on: screen) { Reveal.copy(name) }
            }
            .disabled(name != nil)
            Button(MenuTitle.make(screen == .plugins ? "Copy Marketplace Address" : "Copy Address", unavailable: address)) {
                if let address = model.selectedAddress(on: screen) { Reveal.copy(address) }
            }
            .disabled(address != nil)
            Divider()
            Button("Show To Do in Claude") { app.screen = .todo }
            Divider()
            Button("Open Connector Settings in Browser") { NSWorkspace.shared.open(ClaudeSettingsPage.connectors.webURL) }
            Button("Open Plugin Settings in Browser") { NSWorkspace.shared.open(ClaudeSettingsPage.plugins.webURL) }
            Button("Open Connector Settings in Claude") { NSWorkspace.shared.open(ClaudeSettingsPage.connectors.appURL) }
            Button("Open Plugin Settings in Claude") { NSWorkspace.shared.open(ClaudeSettingsPage.plugins.appURL) }
        }
    }
}

/// The banners of the Plugins screen: Claude Code missing, and how many plugins an account lacks.
struct LocalBanners: View {
    let model: ConnectorsModel
    /// How many plugins an account lacks; `nil` while nothing is read.
    let notInEveryAccount: Int?
    /// Whether every account that is known has every plugin, and there are plugins.
    let isSame: Bool
    @Environment(AppModel.self) private var app

    var body: some View {
        if model.claudeCommandMissing {
            NoticeBanner(
                kind: .error,
                title: "The claude command was not found",
                text: "Install Claude Code, or open the Code tab of the Claude app once. Until then nothing can be made local."
            ) {
                Button("Try Again") { model.loadAll() }
                    .secondaryActionStyle()
            }
        }
        if let count = notInEveryAccount, count > 0 {
            NoticeBanner(
                kind: .wait,
                title: count == 1 ? "1 plugin is not in every account" : "\(count) plugins are not in every account",
                text: "Install one in Claude Code and every account on this Mac can use it there. To add it to an account itself, follow To Do in Claude."
            ) {
                Button("Show To Do in Claude") { app.screen = .todo }
                    .secondaryActionStyle()
            }
        } else if isSame {
            NoticeBanner(kind: .ok, title: "Every account has the same plugins", text: "There is nothing to make equal.")
        }
    }
}
