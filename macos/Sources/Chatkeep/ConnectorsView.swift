import ChatkeepKit
import SwiftUI

/// The connectors Chatkeep hands on to the Claude app, for every account at once, then the ones
/// that only accounts have in Claude itself. Under the table: what is going on with the
/// selected one.
struct ConnectorsView: View {
    @Bindable var model: ConnectorsModel
    @Environment(AppModel.self) private var app

    static let pageHelp = "The services Chatkeep hands on to the Claude app on this Mac, for every account at once. claude.ai in a browser and Claude on a phone do not see them"

    var body: some View {
        content
            // The empty page is as tall as its words: without this the notices above it hang
            // halfway down the window.
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .safeAreaInset(edge: .top, spacing: 0) { banners }
            .pageTitle("Connectors", help: Self.pageHelp)
            .toolbar { toolbar }
            .task {
                // The badges may have read the gateway's list already, but not the rest, and
                // no service was asked for its tools yet.
                if !model.connectorList.hasLoaded { model.loadAll() }
                if !model.hasRefreshed, !model.isRefreshing { model.refreshGateway() }
            }
            .onChange(of: app.accounts.app) { _, claudeApp in
                model.noteClaudeApp(claudeApp)
            }
    }

    // MARK: - Notices

    @ViewBuilder
    private var banners: some View {
        let errors = [model.gatewayList.error, model.refreshError, model.actionError, model.connectorList.error, model.addressError, model.takeoverError].compactMap(\.self)
        let notices = model.notices
        if !errors.isEmpty || !notices.isEmpty || model.address != nil {
            BannerStack {
                if let error = model.gatewayList.error {
                    ErrorNotice(error: error, retry: { model.loadAll() }, dismiss: { model.gatewayList.error = nil })
                }
                if let error = model.refreshError {
                    ErrorNotice(error: error, retry: { model.refreshGateway() }, dismiss: { model.refreshError = nil })
                }
                if let error = model.actionError {
                    ErrorNotice(error: error, dismiss: { model.actionError = nil })
                }
                if let error = model.connectorList.error {
                    ErrorNotice(error: error, retryTitle: "Refresh", retry: { model.loadAll() }, dismiss: { model.connectorList.error = nil })
                }
                if let error = model.addressError {
                    GatewayAddressFailureNotice(error: error, retry: { model.loadAddress() }, dismiss: { model.addressError = nil })
                }
                if let error = model.takeoverError {
                    GatewayAddressFailureNotice(error: error, dismiss: { model.takeoverError = nil })
                }
                ForEach(notices) { notice in
                    GatewayNoticeBanner(notice: notice, model: model)
                }
                // Next to the state of Chatkeep in the Claude app: the other way in, for the
                // apps that take an address.
                if let state = model.address {
                    GatewayAddressBar(state: state, model: model)
                }
            }
        }
    }

    // MARK: - Content

    @ViewBuilder
    private var content: some View {
        let rows = model.rows
        if isLoading {
            LoadingView(text: "Asking each service for its tools…")
        } else if rows.isEmpty, model.gatewayList.hasLoaded {
            ContentUnavailableView {
                Label("No Connectors Yet", systemImage: "powerplug")
            } description: {
                Text("Add a service once. Chatkeep signs in to it and every account of the Claude app gets its tools.")
            } actions: {
                Button("Add Connector…") { model.addConnector(in: app) }
                    .primaryActionStyle()
            }
        } else {
            VStack(spacing: 0) {
                table(rows)
                    .sectionTableStyle()
                if let row = model.selectedRow {
                    TableStrip(title: row.name) {
                        WrappingLayout(spacing: 6) {
                            ForEach(Array(stripChips(of: row).enumerated()), id: \.offset) { _, chip in
                                GatewayChipView(chip: chip, inStrip: true)
                            }
                        }
                    }
                }
            }
            .tableSection()
        }
    }

    /// The first read, and the first time this run that every service is asked for its tools.
    private var isLoading: Bool {
        if !model.gatewayList.hasLoaded { return model.gatewayList.error == nil }
        return model.isRefreshing && !model.hasRefreshed && model.refreshError == nil
    }

    private func stripChips(of row: ConnectorRow) -> [GatewayChip] {
        ConnectorCells.strip(
            row,
            trouble: model.trouble(of: row),
            app: model.appState ?? .notYet,
            renewable: row.gateway?.signIn?.renewable,
            label: model.label(for:),
            time: Self.time
        )
    }

    /// `14:02` today, with the day before it on another day.
    private static func time(_ date: Date) -> String {
        Calendar.current.isDateInToday(date)
            ? date.formatted(date: .omitted, time: .shortened)
            : date.formatted(date: .abbreviated, time: .shortened)
    }

    private func table(_ rows: [ConnectorRow]) -> some View {
        Table(rows, selection: $model.rowSelection) {
            TableColumn("Connector") { row in
                Text(row.name)
            }
            .width(min: 120, ideal: 170)
            TableColumn("Address") { row in
                AddressCell(url: row.shownAddress.url, masked: row.shownAddress.masked)
            }
            .width(min: 160, ideal: 240)
            TableColumn("Sign-in") { row in
                switch ConnectorCells.signIn(row, trouble: model.trouble(of: row)) {
                case .chip(let chip):
                    GatewayChipView(chip: chip)
                case .button(let title):
                    let problem = ConnectorActions.signInProblem(row, list: model.gateway)
                    Button(title) {
                        if let connector = row.gateway { model.signIn(connector, in: app) }
                    }
                    .secondaryActionStyle()
                    .controlSize(.small)
                    .disabled(problem != nil)
                    .help(problem ?? title)
                }
            }
            .width(min: 110, ideal: 130)
            TableColumn("Tools") { row in
                GatewayChipView(chip: ConnectorCells.tools(row))
            }
            .width(min: 100, ideal: 130)
            TableColumn("In Claude") { row in
                GatewayChipView(chip: ConnectorCells.inClaude(row, trouble: model.trouble(of: row), app: model.appState ?? .notYet))
            }
            .width(min: 130, ideal: 160)
        }
        .contextMenu(forSelectionType: ConnectorRow.ID.self) { ids in
            if let row = rows.first(where: { ids.contains($0.id) }) {
                menu(for: row)
            }
        }
    }

    /// The row's own menu: the actions of the toolbar, with Sign Out next to Sign In. An item
    /// that is switched off says why in its own title: a menu shows no tooltip for it.
    @ViewBuilder
    private func menu(for row: ConnectorRow) -> some View {
        if let connector = row.gateway {
            let signIn = ConnectorActions.signInProblem(row, list: model.gateway)
            let signOut = ConnectorActions.signOutProblem(row)
            let tools = ConnectorActions.chooseToolsProblem(row)
            Button(MenuTitle.make("\(ConnectorActions.signInTitle(row))…", unavailable: signIn)) { model.signIn(connector, in: app) }
                .disabled(signIn != nil)
            Button(MenuTitle.make("Sign Out…", unavailable: signOut)) { app.present(.gatewaySignOut(connector)) }
                .disabled(signOut != nil)
            Divider()
            Button(MenuTitle.make("Choose Tools…", unavailable: tools)) { app.present(.gatewayTools(connector)) }
                .disabled(tools != nil)
            Button(ConnectorActions.switchTitle(row)) { model.switchConnector(connector, in: app) }
            Button("Rename…") { app.present(.renameGatewayConnector(connector)) }
            Button("Remove…") { app.present(.removeGatewayConnector(connector)) }
        } else if let prefill = ConnectorActions.addPrefill(row) {
            Button("Add Connector…") { app.present(.addGatewayConnector(name: prefill.name, url: prefill.url)) }
        }
        Divider()
        let copy = ConnectorActions.copyAddressProblem(row)
        Button("Copy Name") { Reveal.copy(row.name) }
        Button(MenuTitle.make("Copy Address", unavailable: copy)) {
            if let address = ConnectorActions.copyableAddress(row) { Reveal.copy(address) }
        }
        .disabled(copy != nil)
    }

    // MARK: - Toolbar

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        let row = model.selectedRow
        ToolbarItemGroup(placement: .primaryAction) {
            ToolbarIconButton("Add Connector", systemImage: "plus", problem: ConnectorActions.addProblem(list: model.gateway)) {
                model.addConnector(in: app)
            }
        }
        ToolbarGap()
        ToolbarItemGroup(placement: .primaryAction) {
            ToolbarIconButton(
                ConnectorActions.signInTitle(row),
                systemImage: row?.gateway?.auth == .key ? "key" : "person.badge.key",
                problem: ConnectorActions.signInProblem(row, list: model.gateway)
            ) {
                if let connector = row?.gateway { model.signIn(connector, in: app) }
            }
            ToolbarIconButton("Choose Tools", systemImage: "checklist", problem: ConnectorActions.chooseToolsProblem(row)) {
                if let connector = row?.gateway { app.present(.gatewayTools(connector)) }
            }
            ToolbarIconButton(ConnectorActions.switchTitle(row), systemImage: "power", problem: ConnectorActions.changeProblem(row)) {
                if let connector = row?.gateway { model.switchConnector(connector, in: app) }
            }
            ToolbarIconButton("Rename", systemImage: "pencil", problem: ConnectorActions.changeProblem(row)) {
                if let connector = row?.gateway { app.present(.renameGatewayConnector(connector)) }
            }
            ToolbarIconButton("Remove", systemImage: "trash", problem: ConnectorActions.changeProblem(row)) {
                if let connector = row?.gateway { app.present(.removeGatewayConnector(connector)) }
            }
        }
        ToolbarGap()
        ToolbarItemGroup(placement: .primaryAction) {
            ToolbarIconButton("Copy Address", systemImage: "doc.on.doc", problem: ConnectorActions.copyAddressProblem(row)) {
                if let address = ConnectorActions.copyableAddress(row) { Reveal.copy(address) }
            }
            ToolbarIconButton("Refresh", systemImage: "arrow.clockwise", problem: ConnectorActions.refreshProblem(isRefreshing: model.isRefreshing)) {
                model.loadAll()
                model.refreshGateway()
                // The notice to open the Claude app again goes once the app was quit.
                app.accounts.loadList()
            }
        }
    }
}

/// One notice of the Connectors page, with its button.
struct GatewayNoticeBanner: View {
    let notice: GatewayNotice
    let model: ConnectorsModel
    @Environment(AppModel.self) private var app

    var body: some View {
        NoticeBanner(kind: kind, title: notice.title, text: notice.text) {
            HStack(spacing: 8) {
                if let action = notice.action, let title = notice.actionTitle {
                    Button(title) { model.perform(action, in: app) }
                        .secondaryActionStyle()
                        .disabled(notice.actionProblem != nil)
                        .help(notice.actionProblem ?? title)
                }
                if notice.dismissible {
                    Button("Dismiss", systemImage: "xmark") { model.restartDismissed = true }
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .help("Hide this message")
                }
            }
        }
    }

    private var kind: NoticeKind {
        switch notice.kind {
        case .decide: .decide
        case .wait: .wait
        case .error: .error
        }
    }
}

/// The gateway as one address on this Mac, for Claude Code in a terminal, Cursor and other
/// apps: off with the button that turns it on, or the address with its key hidden, its state and
/// its actions.
struct GatewayAddressBar: View {
    let state: GatewayAddressState
    let model: ConnectorsModel
    @Environment(AppModel.self) private var app

    static let help = "Claude Code in a terminal, Cursor and other apps on this Mac can use these connectors through one address. It works on this Mac only. Anyone who has the whole address can use your connectors, so keep it to yourself like a password"

    var body: some View {
        HStack(spacing: 10) {
            Image(systemName: "link")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            HStack(spacing: 4) {
                Text("Address").fontWeight(.semibold)
                HelpTip(text: Self.help)
            }
            if let shown = GatewayAddressPart.shown(state), GatewayAddressPart.status(state) != .off {
                AddressCell(url: shown, masked: true)
                    .layoutPriority(-1)
                if let chip = GatewayAddressPart.chip(state) {
                    GatewayChipView(chip: chip)
                }
            } else {
                Text("The address is off.").foregroundStyle(.secondary)
            }
            Spacer(minLength: 8)
            actions
                .controlSize(.small)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .sectionCard()
    }

    @ViewBuilder
    private var actions: some View {
        if GatewayAddressPart.status(state) == .off {
            let turnOn = model.addressProblem(GatewayAddressPart.turnOnProblem)
            Button("Turn On Address…") { app.present(.turnOnGatewayAddress) }
                .secondaryActionStyle()
                .disabled(turnOn != nil)
                .help(turnOn ?? "Keep one address answering on this Mac for Claude Code, Cursor and other apps")
        } else {
            HStack(spacing: 8) {
                let copy = model.addressCopyProblem(GatewayAddressPart.copyAddressProblem)
                let command = model.addressCopyProblem(GatewayAddressPart.copyCommandProblem)
                Button("Copy Address") { model.copyAddress() }
                    .secondaryActionStyle()
                    .disabled(copy != nil)
                    .help(copy ?? "Copy the whole address, for an app that takes one")
                Button("Copy Claude Code Command") { model.copyClaudeCodeCommand() }
                    .secondaryActionStyle()
                    .disabled(command != nil)
                    .help(command ?? "Copy the command that adds the address to Claude Code in a terminal")
                more
            }
        }
    }

    /// The rarer changes, as in the menu of a row: an item that is switched off says why in its
    /// own title.
    private var more: some View {
        let new = model.addressProblem(GatewayAddressPart.newAddressProblem)
        let port = model.addressProblem(GatewayAddressPart.portProblem)
        let turnOff = model.addressProblem(GatewayAddressPart.turnOffProblem)
        return Menu("More") {
            Button(MenuTitle.make("New Address…", unavailable: new)) { app.present(.newGatewayAddress) }
                .disabled(new != nil)
            Button(MenuTitle.make("Change Port…", unavailable: port)) { model.changePort(in: app) }
                .disabled(port != nil)
            Divider()
            Button(MenuTitle.make("Turn Off Address…", unavailable: turnOff)) { app.present(.turnOffGatewayAddress) }
                .disabled(turnOff != nil)
        }
        .pillMenuStyle()
        .fixedSize()
        .help("Make a new address, change its port or turn it off")
    }
}

/// A chip of the Connectors page: green, orange or red, or plain grey words. In the strip under
/// the table plain words are a grey chip, like the others there.
struct GatewayChipView: View {
    let chip: GatewayChip
    var inStrip = false

    var body: some View {
        Group {
            switch chip.tone {
            case .good: Pill(text: chip.text, color: .green, systemImage: chip.symbol)
            case .warning: Pill(text: chip.text, color: Theme.warning, systemImage: chip.symbol)
            case .failure: Pill(text: chip.text, color: Theme.failure, systemImage: chip.symbol)
            case .plain where inStrip: Pill(text: chip.text, color: .secondary, systemImage: chip.symbol)
            case .plain: Text(chip.text).foregroundStyle(.secondary).lineLimit(1)
            }
        }
        .help(chip.help ?? chip.text)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(chip.help.map { "\(chip.text). \($0)" } ?? chip.text)
    }
}

/// An address, with a lock when part of it is hidden.
struct AddressCell: View {
    let url: String?
    let masked: Bool

    var body: some View {
        if let url {
            HStack(spacing: 4) {
                if masked {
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
