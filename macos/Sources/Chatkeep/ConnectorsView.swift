import ChatkeepKit
import SwiftUI

/// Which account has which connector, counted in one column with every account of the selected
/// one under the table, and what is local on this Mac.
struct ConnectorsView: View {
    @Bindable var model: ConnectorsModel
    @Environment(AppModel.self) private var app

    static let pageHelp = """
    Connectors belong to one account and are kept by Anthropic. Chatkeep cannot change them. It shows what the Claude app saved about them on this Mac: the chats of the last 14 days of each account, taken together. Unknown means an account has no chat on this Mac from the last 30 days, so it cannot be told.

    Local means set up in Claude Code on this Mac. That works under every account in Claude Code and in the Code tab of the Claude app. Chat and Cowork do not use it.

    Make Local adds a connector there, so you sign in once for all accounts. What has to change in an account itself is listed under To Do in Claude.
    """

    var body: some View {
        content
            .safeAreaInset(edge: .top, spacing: 0) {
                if model.connectorList.error != nil || model.connectorList.hasLoaded {
                    BannerStack {
                        if let error = model.connectorList.error {
                            ErrorNotice(error: error, retry: { model.loadAll() }, dismiss: { model.connectorList.error = nil })
                        }
                        if model.connectorList.hasLoaded {
                            LocalBanners(
                                model: model,
                                noun: "connectors",
                                notInEveryAccount: model.connectorList.value?.notInEveryAccount,
                                isSame: isSame
                            )
                            unknownBanner
                        }
                    }
                }
            }
            .pageTitle("Connectors", help: Self.pageHelp)
            .toolbar { toolbar }
            .task {
                if !model.connectorList.hasLoaded { model.loadAll() }
            }
    }

    /// Every account that can be told has every connector.
    private var isSame: Bool {
        guard let list = model.connectorList.value else { return false }
        return !list.connectors.isEmpty && list.notInEveryAccount == 0 && list.unknownAccounts.isEmpty
    }

    @ViewBuilder
    private var unknownBanner: some View {
        let unknown = model.connectorList.value?.unknownAccounts ?? []
        if !unknown.isEmpty {
            let one = unknown.count == 1
            NoticeBanner(
                kind: .wait,
                title: "\(NameList.sentence(unknown.map { model.label(for: $0.member) })) \(one ? "has" : "have") not been used on this Mac for over 30 days",
                text: one
                    ? "Chatkeep cannot tell which connectors it has. Open it once in the Claude app and they show here."
                    : "Chatkeep cannot tell which connectors they have. Open each of them once in the Claude app and they show here."
            )
        }
    }

    @ViewBuilder
    private var content: some View {
        if model.connectorList.isLoading, model.connectors.isEmpty {
            LoadingView(text: "Reading connectors…")
        } else if model.connectorList.hasLoaded, model.connectors.isEmpty {
            ContentUnavailableView(
                "No Connectors",
                systemImage: "powerplug",
                description: Text("No account has a connector the Claude app saved on this Mac, and no server is set up here.")
            )
        } else {
            VStack(spacing: 0) {
                table
                    .sectionTableStyle()
                if let connector = model.selectedConnector {
                    AccountStrip(
                        title: connector.name,
                        entries: entries(of: connector),
                        noAccounts: "A server on this Mac. It belongs to no account."
                    ) { entry in
                        help(for: entry, connector: connector)
                    }
                }
            }
            .tableSection()
        }
    }

    private var accounts: [ConnectorAccount] { model.connectorList.value?.accounts ?? [] }

    /// Every account and how it holds the connector. One that comes with every account, or is
    /// set up in the Claude app itself, is there for all of them.
    private func entries(of connector: Connector) -> [AccountEntry] {
        let everyone = connector.builtIn || connector.origin == .desktopApp
        return accounts.map { account in
            AccountEntry(model.label(for: account.member), everyone ? .has : connector.presence(in: account).mark)
        }
    }

    /// The tooltip of one account in the strip: when it last had the connector, or why it is
    /// not known.
    private func help(for entry: AccountEntry, connector: Connector) -> String? {
        guard let account = accounts.first(where: { model.label(for: $0.member) == entry.name }) else { return nil }
        let name = entry.name
        switch entry.mark {
        case .has:
            return connector.lastSeen(in: account).map { "\(name) has \(connector.name), last seen in a chat \(Format.day($0))" }
        case .missing:
            return "\(name) does not have \(connector.name): none of its recent chats had it"
        case .unknown:
            return account.seenAt.map { "Unknown: \(name)'s last chat was \(Format.day($0)), too long ago to tell" }
                ?? "Unknown: the Claude app saved nothing about this account in the last 30 days."
        default:
            return nil
        }
    }

    private var table: some View {
        Table(model.connectors, selection: $model.connectorSelection) {
            TableColumn("Connector") { connector in
                Text(connector.name)
            }
            .width(min: 120, ideal: 170)
            TableColumn("Address") { connector in
                AddressCell(connector: connector)
            }
            .width(min: 160, ideal: 260)
            TableColumn("From") { connector in
                Text(connector.origin.title)
                    .help(Self.originHelp(connector.origin))
            }
            .width(min: 70, ideal: 100)
            TableColumn("Accounts") { connector in
                AccountTallyCell(tally: AccountTally(entries(of: connector)))
            }
            .width(min: 150, ideal: 220)
            TableColumn("Local on This Mac") { connector in
                LocalServerCell(connector: connector, model: model)
            }
            .width(min: 130, ideal: 160)
        }
        .contextMenu(forSelectionType: Connector.ID.self) { ids in
            if let connector = model.connectors.first(where: { ids.contains($0.id) }) {
                // An item that is switched off says why in its own title: a menu shows no
                // tooltip for it.
                let make = model.makeLocalProblem(for: connector)
                let remove = model.removeLocalProblem(for: connector)
                let copy = ConnectorsModel.copyAddressProblem(for: connector)
                Button(MenuTitle.make("Make Local…", unavailable: make)) { app.present(.makeConnectorLocal(connector)) }
                    .disabled(make != nil)
                Button(MenuTitle.make("Remove Local…", unavailable: remove)) { app.present(.removeLocalConnector(connector)) }
                    .disabled(remove != nil)
                Divider()
                Button("Copy Name") { Reveal.copy(connector.name) }
                Button(MenuTitle.make("Copy Address", unavailable: copy)) {
                    if let url = connector.url { Reveal.copy(url) }
                }
                .disabled(copy != nil)
            }
        }
    }

    static func originHelp(_ origin: Connector.Origin) -> String {
        switch origin {
        case .anthropic: "Anthropic runs this connector itself. It comes with the account."
        case .custom: "An account added this connector itself."
        case .desktopApp: "Set up in the Claude app itself, for Chat and Cowork under every account."
        case .server: "Only set up in Claude Code on this Mac."
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            ToolbarIconButton(
                "Make Local",
                systemImage: "arrow.down.to.line",
                problem: model.makeLocalToolbarProblem(on: .connectors)
            ) {
                model.makeLocal(on: .connectors, in: app)
            }
            ToolbarIconButton("Remove Local", systemImage: "trash", problem: model.removeLocalProblem(on: .connectors)) {
                model.removeLocal(on: .connectors, in: app)
            }
            ToolbarIconButton("Copy Address", systemImage: "doc.on.doc", problem: model.copyAddressProblem(on: .connectors)) {
                if let address = model.selectedAddress(on: .connectors) { Reveal.copy(address) }
            }
            ToolbarIconButton("Refresh", systemImage: "arrow.clockwise") { model.loadAll() }
        }
    }
}

/// The address of a connector, with a lock when part of it is hidden.
struct AddressCell: View {
    let connector: Connector

    var body: some View {
        if let url = connector.url {
            HStack(spacing: 4) {
                if connector.urlMasked {
                    Image(systemName: "lock.fill")
                        .foregroundStyle(.secondary)
                        .help("Part of this address is hidden because it may hold a secret.")
                        .accessibilityLabel("Part of the address is hidden")
                }
                Text(url)
                    .font(.callout.monospaced())
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(url)
            }
        } else {
            Text("It has no address.").foregroundStyle(.tertiary)
        }
    }
}

/// Where a connector is local, with the details in the tooltips.
struct LocalServerCell: View {
    let connector: Connector
    let model: ConnectorsModel

    var body: some View {
        HStack(spacing: 4) {
            if connector.local.isEmpty {
                Text(connector.builtIn ? "Comes with the account" : "Not local")
                    .foregroundStyle(.secondary)
            }
            ForEach(connector.local, id: \.self) { server in
                switch server.source {
                case .claudeCode:
                    Pill(text: "Local", color: .green, systemImage: "checkmark")
                        .help("In Claude Code as \(server.name). Ready under every account in Claude Code and in the Code tab of the Claude app.")
                case .desktopConfig:
                    Text("Desktop app").foregroundStyle(.secondary)
                        .help("Set up in the settings of the Claude app as \(server.name). Chat and Cowork use it under every account.")
                case .extension:
                    Text("Extension").foregroundStyle(.secondary)
                        .help("An extension of the Claude app: \(server.name). Chat and Cowork use it under every account.")
                case .unknown(let raw):
                    Text(raw).foregroundStyle(.secondary)
                        .help("Set up on this Mac as \(server.name), in a place this version of the app does not know yet: \(raw).")
                }
            }
            if !connector.duplicateIn.isEmpty {
                Image(systemName: "exclamationmark.triangle.fill")
                    .foregroundStyle(Theme.warning)
                    .help(duplicateWords)
                    .accessibilityLabel(duplicateWords)
            }
        }
    }

    private var duplicateWords: String {
        let accounts = NameList.sentence(connector.duplicateIn.map { model.label(for: $0) })
        return "Also a connector of \(accounts). Claude Code in a terminal then uses the local one only; the Code tab of the Claude app may list its tools twice. See To Do in Claude."
    }
}
