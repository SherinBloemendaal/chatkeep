import AppKit
import ChatkeepKit
import SwiftUI

/// What the Connectors, Plugins and To Do in Claude screens read. They share it: the to-do list
/// is worked out from the same accounts, and the sidebar counts its steps.
@Observable
final class ConnectorsModel {
    let runner: ChatkeepRunner
    var connectorSelection: Connector.ID?
    var pluginSelection: Plugin.ID?
    let connectorList = Loadable<ConnectorList>()
    let pluginList = Loadable<PluginList>()
    let connectorTodo = Loadable<TodoList>()
    let pluginTodo = Loadable<TodoList>()

    init(runner: ChatkeepRunner) {
        self.runner = runner
    }

    var hasLoaded: Bool { connectorList.hasLoaded || pluginList.hasLoaded }

    func loadAll() {
        connectorList.load(CLI.connectors(), with: runner) { $0.data }
        pluginList.load(CLI.plugins(), with: runner) { $0.data }
        loadTodo()
    }

    /// The steps left in Claude, also for the sidebar badge before the screens are opened.
    func loadTodo() {
        connectorTodo.load(CLI.connectorsTodo(), with: runner) { $0.data }
        pluginTodo.load(CLI.pluginsTodo(), with: runner) { $0.data }
    }

    var connectors: [Connector] { connectorList.value?.connectors ?? [] }
    var plugins: [Plugin] { pluginList.value?.plugins ?? [] }
    var selectedConnector: Connector? { connectors.first { $0.id == connectorSelection } }
    var selectedPlugin: Plugin? { plugins.first { $0.id == pluginSelection } }

    var todo: TodoList {
        (connectorTodo.value ?? TodoList()).merging(pluginTodo.value ?? TodoList())
    }

    var isLoadingTodo: Bool { connectorTodo.isLoading || pluginTodo.isLoading }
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
        return accounts.first { $0.member == member }?.label ?? Format.shortID(member)
    }

    /// Whether the tool found no `claude` command, so nothing local can be changed.
    var claudeCommandMissing: Bool {
        if let list = connectorList.value { return list.claudeCommand == nil }
        if let list = pluginList.value { return list.claudeCommand == nil }
        return false
    }

    private static let noCommand = "The claude command was not found. Install Claude Code, or open the Code tab of the Claude app once."
    private static let otherScreen = "Open Connectors or Plugins first."

    // MARK: - Why an action cannot run, for a tooltip or a menu title; `nil` when it can

    func makeLocalProblem(for connector: Connector) -> String? {
        if claudeCommandMissing { return Self.noCommand }
        return connector.canMakeLocal ? nil : (connector.makeLocalBlocked ?? "This connector cannot be made local.")
    }

    func removeLocalProblem(for connector: Connector) -> String? {
        if claudeCommandMissing { return Self.noCommand }
        return connector.canRemoveLocal ? nil : (connector.removeLocalBlocked ?? "This is not local on this Mac.")
    }

    func makeLocalProblem(for plugin: Plugin) -> String? {
        if claudeCommandMissing { return Self.noCommand }
        return plugin.canMakeLocal ? nil : (plugin.makeLocalBlocked ?? "This plugin cannot be made local.")
    }

    func removeLocalProblem(for plugin: Plugin) -> String? {
        if claudeCommandMissing { return Self.noCommand }
        return plugin.canRemoveLocal ? nil : (plugin.removeLocalBlocked ?? "This is not installed on this Mac.")
    }

    static func copyAddressProblem(for connector: Connector) -> String? {
        if connector.url == nil { return "It has no address." }
        return connector.urlMasked ? "Part of this address is hidden because it may hold a secret. Copy it from the account that has it." : nil
    }

    static func copyAddressProblem(for plugin: Plugin) -> String? {
        plugin.upstreamUrl == nil ? "It comes from no marketplace." : nil
    }

    /// Why Make Local cannot run on `screen` now.
    func makeLocalProblem(on screen: Screen) -> String? {
        switch screen {
        case .connectors:
            guard let connector = selectedConnector else { return "Select a connector first." }
            return makeLocalProblem(for: connector)
        case .plugins:
            guard let plugin = selectedPlugin else { return "Select a plugin first." }
            return makeLocalProblem(for: plugin)
        default:
            return Self.otherScreen
        }
    }

    /// Why Make Local in the toolbar cannot run: as `makeLocalProblem(on:)`, and once something
    /// is selected, saying that it cannot be made local.
    func makeLocalToolbarProblem(on screen: Screen) -> String? {
        let thing: String
        switch screen {
        case .connectors:
            guard selectedConnector != nil else { return makeLocalProblem(on: screen) }
            thing = "connector"
        case .plugins:
            guard selectedPlugin != nil else { return makeLocalProblem(on: screen) }
            thing = "plugin"
        default:
            return makeLocalProblem(on: screen)
        }
        guard let problem = makeLocalProblem(on: screen) else { return nil }
        let start = "This \(thing) cannot be made local."
        return problem.hasPrefix(start) ? problem : "\(start) \(problem)"
    }

    func removeLocalProblem(on screen: Screen) -> String? {
        switch screen {
        case .connectors:
            guard let connector = selectedConnector else { return "Select a connector first." }
            return removeLocalProblem(for: connector)
        case .plugins:
            guard let plugin = selectedPlugin else { return "Select a plugin first." }
            return removeLocalProblem(for: plugin)
        default:
            return Self.otherScreen
        }
    }

    func copyNameProblem(on screen: Screen) -> String? {
        switch screen {
        case .connectors: selectedConnector == nil ? "Select a connector first." : nil
        case .plugins: selectedPlugin == nil ? "Select a plugin first." : nil
        default: Self.otherScreen
        }
    }

    func copyAddressProblem(on screen: Screen) -> String? {
        switch screen {
        case .connectors:
            guard let connector = selectedConnector else { return "Select a connector first." }
            return Self.copyAddressProblem(for: connector)
        case .plugins:
            guard let plugin = selectedPlugin else { return "Select a plugin first." }
            return Self.copyAddressProblem(for: plugin)
        default:
            return Self.otherScreen
        }
    }

    // MARK: - Actions

    func makeLocal(on screen: Screen, in app: AppModel) {
        guard makeLocalProblem(on: screen) == nil else { return }
        switch screen {
        case .connectors: if let selectedConnector { app.present(.makeConnectorLocal(selectedConnector)) }
        case .plugins: if let selectedPlugin { app.present(.makePluginLocal(selectedPlugin)) }
        default: break
        }
    }

    func removeLocal(on screen: Screen, in app: AppModel) {
        guard removeLocalProblem(on: screen) == nil else { return }
        switch screen {
        case .connectors: if let selectedConnector { app.present(.removeLocalConnector(selectedConnector)) }
        case .plugins: if let selectedPlugin { app.present(.removeLocalPlugin(selectedPlugin)) }
        default: break
        }
    }

    /// The name and address of what is selected on `screen`, for the Copy items.
    func selectedName(on screen: Screen) -> String? {
        switch screen {
        case .connectors: selectedConnector?.name
        case .plugins: selectedPlugin?.title
        default: nil
        }
    }

    func selectedAddress(on screen: Screen) -> String? {
        switch screen {
        case .connectors: selectedConnector.flatMap { $0.urlMasked ? nil : $0.url }
        case .plugins: selectedPlugin?.upstreamUrl
        default: nil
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
            let make = model.makeLocalProblem(on: screen)
            let remove = model.removeLocalProblem(on: screen)
            let name = model.copyNameProblem(on: screen)
            let address = model.copyAddressProblem(on: screen)
            Button(MenuTitle.make("Make Local…", unavailable: make)) { model.makeLocal(on: screen, in: app) }
                .disabled(make != nil)
            Button(MenuTitle.make("Remove Local…", unavailable: remove)) { model.removeLocal(on: screen, in: app) }
                .disabled(remove != nil)
            Divider()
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

// MARK: - Cells shared by the Connectors and Plugins screens

/// The banners the Connectors and Plugins screens share: Claude Code missing, and how many rows
/// an account lacks.
struct LocalBanners: View {
    let model: ConnectorsModel
    /// `connectors` or `plugins`, for the sentences.
    let noun: String
    /// How many rows an account lacks; `nil` while nothing is read.
    let notInEveryAccount: Int?
    /// Whether every account that is known has every row, and there are rows.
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
                title: count == 1 ? "1 \(singular) is not in every account" : "\(count) \(noun) are not in every account",
                text: noun == "plugins"
                    ? "Install one in Claude Code and every account on this Mac can use it there. To add it to an account itself, follow To Do in Claude."
                    : "Make one local and every account on this Mac can use it in Claude Code. To add it to an account itself, follow To Do in Claude."
            ) {
                Button("Show To Do in Claude") { app.screen = .todo }
                    .secondaryActionStyle()
            }
        } else if isSame {
            NoticeBanner(kind: .ok, title: "Every account has the same \(noun)", text: "There is nothing to make equal.")
        }
    }

    private var singular: String { String(noun.dropLast()) }
}
