import Foundation

/// Whether the Claude app starts Chatkeep, as the Connectors page tells it.
public enum GatewayAppState: Sendable, Hashable {
    /// The app's settings start this very Chatkeep.
    case ready
    /// Chatkeep was never added, as far as this app remembers.
    case notYet
    /// Chatkeep was in the app, and its line is gone or starts another chatkeep.
    case gone
    /// The Claude app was not found on this Mac.
    case noDesktopApp

    /// `wasInstalled`: this app once saw Chatkeep in the Claude app (its own preference).
    public static func of(_ app: GatewayApp, wasInstalled: Bool) -> Self {
        if app.installed, app.pointsHere { return .ready }
        guard app.configPath != nil else { return .noDesktopApp }
        return app.installed || wasInstalled ? .gone : .notYet
    }
}

/// What is wrong with a connector of the gateway now.
public enum GatewayTrouble: Sendable, Hashable {
    /// The sign-in ran out and could not be renewed, or the server refused it.
    case signInRanOut
    /// Chatkeep has no key for it any more: its Keychain item is gone.
    case noKey
    /// The server refused the key Chatkeep has for it.
    case keyRefused
    /// The Keychain refused to give Chatkeep the sign-in.
    case keychain
    /// The server does not answer; since the time of the first failure Chatkeep saw.
    case notAnswering(since: Date?)
    /// Anything else, in the tool's own sentence.
    case failing(String)

    /// From the connector as `gateway ls` gives it and what the last refresh of this run said
    /// about it; the refresh is newer, so its reason goes first. A good refresh or sign-in clears
    /// `last_error`, so an old refresh answer counts only while the error it explains is still
    /// there.
    public static func of(_ connector: GatewayConnector, refreshed: GatewayRefresh.Entry?) -> Self? {
        if connector.state == .signInAgain { return connector.auth == .key ? .noKey : .signInRanOut }
        guard let error = connector.lastError else { return nil }
        let reason = refreshed.flatMap { $0.ok ? nil : $0.reason } ?? error.reason
        return switch GatewayRefusal(reason: reason) {
        case .unreachable: .notAnswering(since: error.at)
        case .keychainUnavailable: .keychain
        case .keyRefused: .keyRefused
        case .signInNeeded: connector.auth == .key ? .noKey : .signInRanOut
        default: .failing(error.message)
        }
    }

    /// Whether Claude gets no tools of it until the user acts.
    public var stopsTheTools: Bool {
        switch self {
        case .signInRanOut, .noKey, .keyRefused, .keychain: true
        case .notAnswering, .failing: false
        }
    }
}

/// One row of the Connectors page: a connector of the gateway, or one that only Claude accounts
/// have, of Anthropic or with an address of its own.
public enum ConnectorRow: Sendable, Hashable, Identifiable {
    case gateway(GatewayConnector)
    case inClaude(Connector)

    public var id: String {
        switch self {
        case .gateway(let connector): "gateway:\(connector.key)"
        case .inClaude(let connector): "claude:\(connector.key)"
        }
    }

    public var name: String {
        switch self {
        case .gateway(let connector): connector.name
        case .inClaude(let connector): connector.name
        }
    }

    /// The address the Address column shows, and whether part of it is hidden. A connector of
    /// Anthropic has none Chatkeep can use.
    public var shownAddress: (url: String?, masked: Bool) {
        switch self {
        case .gateway(let connector): (connector.urlShown, connector.urlMasked)
        case .inClaude(let connector): connector.builtIn ? (nil, false) : (connector.url, connector.urlMasked)
        }
    }

    public var gateway: GatewayConnector? {
        if case .gateway(let connector) = self { return connector }
        return nil
    }

    public var inClaude: Connector? {
        if case .inClaude(let connector) = self { return connector }
        return nil
    }

    /// The gateway's connectors in the order they were added, then the connectors of Claude
    /// accounts that do not go through the gateway. Servers that are only local on this Mac
    /// (Claude Code, the app's own settings, Chatkeep itself) are left out.
    public static func rows(gateway: GatewayList?, claude: ConnectorList?) -> [ConnectorRow] {
        let ours = gateway?.connectors ?? []
        let theirs = (claude?.connectors ?? []).filter { row in
            guard row.builtIn || !row.accounts.isEmpty else { return false }
            return !GatewayAddress.goesThroughGateway(row, gateway: ours)
        }
        return ours.map(ConnectorRow.gateway) + theirs.map(ConnectorRow.inClaude)
    }
}

/// Addresses as the page compares them.
public enum GatewayAddress {
    /// The address without spaces around it and without a closing `/`, scheme and host in
    /// lower case: a closing `/` makes no difference to the tool either.
    public static func normalized(_ address: String) -> String {
        var text = address.trimmingCharacters(in: .whitespacesAndNewlines)
        while text.hasSuffix("/") { text.removeLast() }
        guard var parts = URLComponents(string: text), let scheme = parts.scheme, let host = parts.host else { return text }
        parts.scheme = scheme.lowercased()
        parts.host = host.lowercased()
        return parts.string ?? text
    }

    public static func same(_ one: String, _ other: String) -> Bool {
        normalized(one) == normalized(other)
    }

    /// Whether a connector of Claude accounts has the address of a gateway connector. The tool
    /// names the accounts and names of such connectors in `also_in_claude`, from the whole
    /// address; an address as shown is compared too, for an account the tool did not name.
    public static func goesThroughGateway(_ row: Connector, gateway: [GatewayConnector]) -> Bool {
        gateway.contains { connector in
            let named = row.accounts.contains { holder in
                connector.alsoInClaude.contains { $0.member == holder.member && $0.name == holder.name }
            }
            return named || row.url.map { same($0, connector.urlShown) } == true
        }
    }

    /// The gateway connector that has this whole address already.
    public static func owner(of address: String, in list: GatewayList?) -> GatewayConnector? {
        list?.connectors.first { same($0.url, address) }
    }
}

/// A small label in a cell or in the strip under the table.
public struct GatewayChip: Sendable, Hashable {
    public enum Tone: Sendable, Hashable {
        /// A green chip.
        case good
        /// Plain grey words, no chip.
        case plain
        /// An orange chip.
        case warning
        /// A red chip.
        case failure
    }

    public var text: String
    public var tone: Tone
    public var symbol: String?
    /// What the chip means, when the words alone do not say it.
    public var help: String?

    public init(_ text: String, _ tone: Tone, symbol: String? = nil, help: String? = nil) {
        self.text = text
        self.tone = tone
        self.symbol = symbol
        self.help = help
    }
}

/// The Sign-in column: a chip, or a button for a connector that was never signed in.
public enum SignInCell: Sendable, Hashable {
    case chip(GatewayChip)
    case button(String)
}

/// What each column and the strip under the table say about a row.
public enum ConnectorCells {
    /// `Sign In…` for a connector that signs in in the browser, `Add Key…` for one with a key.
    public static func signInButton(_ connector: GatewayConnector) -> String {
        connector.auth == .key ? "Add Key…" : "Sign In…"
    }

    public static func signIn(_ row: ConnectorRow, trouble: GatewayTrouble?) -> SignInCell {
        guard let connector = row.gateway else {
            let builtIn = row.inClaude?.builtIn == true
            return .chip(GatewayChip(
                builtIn ? "With the account" : "In each account",
                .plain,
                help: builtIn
                    ? "Anthropic runs it. It is connected with the account, in Claude."
                    : "Each account that has it signs in to it in Claude."
            ))
        }
        if connector.auth == .none {
            return .chip(GatewayChip("Not needed", .plain, help: "This service needs no sign-in."))
        }
        if trouble == .keychain {
            return .chip(GatewayChip("Unknown", .plain, help: "Chatkeep could not read its sign-ins from the Keychain."))
        }
        if trouble == .noKey {
            return .chip(GatewayChip("No key", .warning, symbol: "exclamationmark.triangle.fill", help: "Chatkeep has no key for \(connector.name) any more."))
        }
        if trouble == .keyRefused {
            return .chip(GatewayChip("Key refused", .warning, symbol: "exclamationmark.triangle.fill", help: "\(connector.name) does not accept the key Chatkeep has for it."))
        }
        switch connector.state {
        case .ready:
            return connector.auth == .key
                ? .chip(GatewayChip("Key saved", .good, symbol: "checkmark", help: "Its key is in the Keychain of this Mac."))
                : .chip(GatewayChip("Signed in", .good, symbol: "checkmark", help: "Its sign-in is in the Keychain of this Mac."))
        case .signInAgain:
            return .chip(GatewayChip("Sign in again", .warning, symbol: "exclamationmark.triangle.fill", help: "Its sign-in ran out and could not be renewed."))
        case .signedOut, .unknown:
            return .button(signInButton(connector))
        }
    }

    public static func tools(_ row: ConnectorRow) -> GatewayChip {
        guard let connector = row.gateway else {
            return row.inClaude?.builtIn == true
                ? GatewayChip("Of Anthropic", .plain, help: "Anthropic decides which tools it has.")
                : GatewayChip("In each account", .plain, help: "Each account chooses its tools in Claude.")
        }
        guard connector.toolsReadAt != nil else {
            return connector.auth == .none
                ? GatewayChip("Not read yet", .plain, help: "Choose Refresh to ask it for its tools.")
                : GatewayChip("Sign in to see them", .plain)
        }
        return GatewayChip(toolCount(connector), .plain)
    }

    /// `12 of 14 on`, `All 23 on`, `1 on`, `No tools`.
    public static func toolCount(_ connector: GatewayConnector) -> String {
        if connector.toolsTotal == 0 { return "No tools" }
        guard connector.toolsEnabled == connector.toolsTotal else { return "\(connector.toolsEnabled) of \(connector.toolsTotal) on" }
        return connector.toolsTotal == 1 ? "1 on" : "All \(connector.toolsTotal) on"
    }

    /// Whether Claude gets its tools through Chatkeep now, and if not, why.
    public static func inClaude(_ row: ConnectorRow, trouble: GatewayTrouble?, app: GatewayAppState) -> GatewayChip {
        guard let connector = row.gateway else {
            return GatewayChip("Per account, in Claude", .plain, help: "Each account connects it itself, in Claude.")
        }
        if !connector.enabled {
            return GatewayChip("Switched off", .plain, help: "Claude gets none of its tools. Its sign-in is kept.")
        }
        if connector.state == .signedOut {
            return GatewayChip("Not yet", .plain, help: connector.auth == .key ? "Give Chatkeep its key first." : "Sign in to it first.")
        }
        if app != .ready {
            return GatewayChip("Not yet", .plain, help: "Chatkeep is not in the Claude app.")
        }
        switch trouble {
        case .signInRanOut?, .noKey?, .keyRefused?:
            return GatewayChip("Stopped", .warning, symbol: "exclamationmark.triangle.fill", help: "Claude gets a clear message instead of its tools until you sign in again.")
        case .keychain?:
            return GatewayChip("Stopped", .warning, symbol: "exclamationmark.triangle.fill", help: "The Keychain refused to give Chatkeep the sign-in.")
        case .notAnswering?:
            return GatewayChip("Does not answer", .failure, symbol: "exclamationmark.octagon.fill", help: "Chatkeep tries again every minute.")
        case .failing(let message)?:
            return GatewayChip("Gives an error", .failure, symbol: "exclamationmark.octagon.fill", help: message)
        case nil:
            return GatewayChip("Through Chatkeep", .good, symbol: "checkmark", help: "Every account of the Claude app on this Mac gets its tools.")
        }
    }

    /// The chips of the strip under the table, for the selected row. `renewable` is what the
    /// last sign-in said; `nil` when there was none. `label` names an account as
    /// every screen does, `time` writes a time of day.
    public static func strip(
        _ row: ConnectorRow,
        trouble: GatewayTrouble?,
        app: GatewayAppState,
        renewable: Bool?,
        label: (String) -> String,
        time: (Date) -> String
    ) -> [GatewayChip] {
        guard let connector = row.gateway else { return claudeStrip(row.inClaude, label: label) }
        var chips: [GatewayChip] = []
        if case .chip(let chip) = signIn(row, trouble: trouble), chip.tone != .plain {
            chips.append(chip)
        }
        if connector.auth == .oauth, connector.state == .ready, renewable == true {
            chips.append(GatewayChip("The sign-in renews by itself", .plain))
        }
        if connector.toolsReadAt != nil, connector.toolsTotal > 0 {
            let count = switch (connector.toolsEnabled, connector.toolsTotal) {
            case (1, 1): "1 tool on"
            case let (on, total) where on == total: "All \(total) tools on"
            case let (on, total): "\(on) of \(total) tools on"
            }
            chips.append(GatewayChip(count, .plain))
        }
        chips.append(GatewayChip("In Claude: \(connector.prefix)__…", .plain, help: "In Claude its tools are called \(connector.prefix)__ and their own name."))
        switch trouble {
        case .notAnswering(let since)?:
            chips.append(GatewayChip(since.map { "No answer since \(time($0))" } ?? "No answer", .failure, symbol: "exclamationmark.octagon.fill"))
        case .signInRanOut?:
            chips.append(GatewayChip("The sign-in ran out", .warning, symbol: "exclamationmark.triangle.fill"))
        case .failing(let message)?:
            chips.append(GatewayChip(message, .failure, symbol: "exclamationmark.octagon.fill"))
        case .noKey?:
            chips.append(GatewayChip("The key is gone", .warning, symbol: "exclamationmark.triangle.fill"))
        case .keyRefused?, .keychain?, nil:
            break
        }
        if !connector.enabled {
            chips.append(GatewayChip("Switched off", .plain))
        }
        let twice = twiceIn(connector, app: app, label: label)
        if !twice.isEmpty {
            chips.append(GatewayChip(
                "Twice in \(AccountNames.short(twice))",
                .warning,
                symbol: "exclamationmark.triangle.fill",
                help: "\(NameList.sentence(twice)) also connect it in Claude itself, so they see its tools twice."
            ))
        }
        return chips
    }

    private static func claudeStrip(_ connector: Connector?, label: (String) -> String) -> [GatewayChip] {
        guard let connector else { return [] }
        if connector.builtIn {
            return [
                GatewayChip("Of Anthropic: it has no address Chatkeep can sign in to", .plain),
                GatewayChip("Connect it per account, in Claude", .plain),
            ]
        }
        var chips: [GatewayChip] = []
        let holders = connector.accounts.map { label($0.member) }
        if !holders.isEmpty {
            chips.append(GatewayChip("In \(AccountNames.short(holders))", .plain, help: "\(NameList.sentence(holders)) connect it in Claude."))
        }
        chips.append(connector.urlMasked
            ? GatewayChip("Part of its address is hidden", .plain, help: "Chatkeep hides part of the address because it may hold a secret. Copy it from Claude to add it here.")
            : GatewayChip("Add it to Chatkeep and every account gets it", .plain))
        return chips
    }

    /// The accounts that see the tools of a connector twice: it goes through Chatkeep and they
    /// connect its address in Claude too. Only while Claude gets its tools through Chatkeep.
    public static func twiceIn(_ connector: GatewayConnector, app: GatewayAppState, label: (String) -> String) -> [String] {
        guard app == .ready, connector.listed else { return [] }
        var seen = Set<String>()
        return connector.alsoInClaude.compactMap { also in
            seen.insert(also.member).inserted ? label(also.member) : nil
        }
    }
}

/// A notice above the table of the Connectors page.
public struct GatewayNotice: Sendable, Hashable, Identifiable {
    public enum Kind: Sendable, Hashable {
        case decide
        case wait
        case error
    }

    /// What the notice's button does.
    public enum Action: Sendable, Hashable {
        case install
        /// Sign in, or give a key, to this connector.
        case signIn(key: String)
        /// Ask this connector for its tools now.
        case tryNow(key: String)
        /// Ask every connector again.
        case tryAgain
        case chooseTools(key: String)
        case showTodo
    }

    public var id: String
    public var kind: Kind
    public var title: String
    public var text: String
    public var action: Action?
    public var actionTitle: String?
    /// Why the button cannot be used; `nil` when it can.
    public var actionProblem: String?
    /// Whether the user can close it.
    public var dismissible = false

    /// Above this many tools on in total, the page suggests switching some off.
    public static let manyTools = 80

    /// Every notice the page shows, most urgent first: what stops the whole gateway, then
    /// what stops one connector, then advice.
    public static func notices(
        list: GatewayList,
        app: GatewayAppState,
        troubles: [String: GatewayTrouble],
        showsRestart: Bool,
        label: (String) -> String
    ) -> [GatewayNotice] {
        var notices: [GatewayNotice] = []
        let connectors = list.connectors
        if connectors.contains(where: { troubles[$0.key] == .keychain }) {
            notices.append(GatewayNotice(
                id: "keychain", kind: .error,
                title: "Chatkeep could not read its sign-ins from the Keychain",
                text: "Without them it hands no tools on to Claude. Unlock the Keychain of this Mac and try again.",
                action: .tryAgain, actionTitle: "Try Again"
            ))
        }
        switch app {
        case .ready:
            if showsRestart {
                notices.append(GatewayNotice(
                    id: "restart", kind: .decide,
                    title: "Quit the Claude app and open it again",
                    text: "The Claude app loads Chatkeep when it starts. Chatkeep does not quit the app for you.",
                    dismissible: true
                ))
            }
        case .gone:
            notices.append(GatewayNotice(
                id: "gone", kind: .error,
                title: "Chatkeep is no longer in the Claude app",
                text: "Its line is gone from the settings of the app, so Claude has none of these tools now. Your connectors and sign-ins here are kept.",
                action: .install, actionTitle: "Add Again…"
            ))
        case .notYet:
            notices.append(GatewayNotice(
                id: "not-yet", kind: .decide,
                title: "Chatkeep is not in the Claude app yet",
                text: "Add it once. After that every account of the Claude app on this Mac has the tools below.",
                action: .install, actionTitle: "Add to Claude App…"
            ))
        case .noDesktopApp:
            notices.append(GatewayNotice(
                id: "no-app", kind: .wait,
                title: "The Claude app is not on this Mac",
                text: "Chatkeep hands these tools on to the Claude app. Install it, then add Chatkeep to it.",
                action: .install, actionTitle: "Add to Claude App…",
                actionProblem: ConnectorActions.noDesktopApp
            ))
        }
        for connector in connectors {
            switch troubles[connector.key] {
            case .signInRanOut?:
                notices.append(GatewayNotice(
                    id: "sign-in:\(connector.key)", kind: .decide,
                    title: "\(connector.name) has to sign in again",
                    text: "Its sign-in could not be renewed. Until then Claude gets a clear message when it uses a tool of \(connector.name). The other connectors go on.",
                    action: .signIn(key: connector.key), actionTitle: ConnectorCells.signInButton(connector)
                ))
            case .noKey?:
                notices.append(GatewayNotice(
                    id: "no-key:\(connector.key)", kind: .decide,
                    title: "\(connector.name) has no key any more",
                    text: "Chatkeep did not find its key in the Keychain. Until it has one, Claude gets a clear message when it uses a tool of \(connector.name). The other connectors go on.",
                    action: .signIn(key: connector.key), actionTitle: "Add Key…"
                ))
            case .keyRefused?:
                notices.append(GatewayNotice(
                    id: "key:\(connector.key)", kind: .decide,
                    title: "\(connector.name) does not accept its key any more",
                    text: "Until it has a new key, Claude gets a clear message when it uses a tool of \(connector.name). The other connectors go on.",
                    action: .signIn(key: connector.key), actionTitle: "Change Key…"
                ))
            case .notAnswering?:
                notices.append(GatewayNotice(
                    id: "answer:\(connector.key)", kind: .error,
                    title: "\(connector.name) does not answer",
                    text: "Chatkeep tries again every minute. Until then Claude gets a clear message when it uses a tool of \(connector.name).",
                    action: .tryNow(key: connector.key), actionTitle: "Try Now"
                ))
            case .keychain?, .failing?, nil:
                break
            }
        }
        let twice = connectors.filter { !ConnectorCells.twiceIn($0, app: app, label: label).isEmpty }
        if twice.count == 1, let connector = twice.first {
            let accounts = ConnectorCells.twiceIn(connector, app: app, label: label)
            let count = accounts.count == 1 ? "1 account" : "\(accounts.count) accounts"
            notices.append(GatewayNotice(
                id: "twice", kind: .decide,
                title: "\(connector.name) is also connected in Claude itself, in \(count)",
                text: "\(NameList.sentence(accounts)) \(accounts.count == 1 ? "sees" : "see") its tools twice. Remove it there; the steps are in To Do in Claude.",
                action: .showTodo, actionTitle: "Go to To Do in Claude"
            ))
        } else if twice.count > 1 {
            notices.append(GatewayNotice(
                id: "twice", kind: .decide,
                title: "\(twice.count) connectors are also connected in Claude itself",
                text: "Accounts that connect them there see their tools twice. Remove them there; the steps are in To Do in Claude.",
                action: .showTodo, actionTitle: "Go to To Do in Claude"
            ))
        }
        let listed = app == .ready ? connectors.filter(\.listed) : []
        let total = listed.reduce(0) { $0 + $1.toolsEnabled }
        if total > manyTools, let most = listed.max(by: { $0.toolsEnabled < $1.toolsEnabled }) {
            notices.append(GatewayNotice(
                id: "many-tools", kind: .wait,
                title: "\(total) tools go to Claude",
                text: "Claude reads the list of tools in every chat, so a long list makes chats slower and more costly. Switch off what you do not use.",
                action: .chooseTools(key: most.key), actionTitle: "Choose Tools…"
            ))
        }
        return notices
    }

    /// Whether the notice to quit and open the Claude app shows: after an install in this run,
    /// until the user closes it or the app was seen quit since (it then loads Chatkeep when it
    /// starts, so there is nothing left to say).
    public static func showsRestart(installedThisRun: Bool, dismissed: Bool, quitSinceInstall: Bool) -> Bool {
        installedThisRun && !dismissed && !quitSinceInstall
    }
}

/// The actions of the Connectors page, and why one cannot be used now.
public enum ConnectorActions {
    static let selectFirst = "Select a connector first."
    static let noDesktopApp = "The Claude app was not found on this Mac."

    /// Why a row is not one Chatkeep can change; `nil` for a connector of the gateway.
    static func notOurs(_ row: ConnectorRow?) -> String? {
        guard let row else { return selectFirst }
        guard let connector = row.inClaude else { return nil }
        return connector.builtIn
            ? "Anthropic runs this connector. Connect it per account, in Claude."
            : "This connector is in Claude itself, not in Chatkeep. Add it to Chatkeep first."
    }

    /// `Sign In`, or for a connector with a key `Change Key` (`Add Key` while it has none).
    public static func signInTitle(_ row: ConnectorRow?) -> String {
        guard let connector = row?.gateway, connector.auth == .key else { return "Sign In" }
        return connector.state == .ready ? "Change Key" : "Add Key"
    }

    public static func switchTitle(_ row: ConnectorRow?) -> String {
        guard let connector = row?.gateway else { return "Switch On or Off" }
        return connector.enabled ? "Switch Off" : "Switch On"
    }

    /// Add Connector: always, once the list is read.
    public static func addProblem(list: GatewayList?) -> String? {
        list == nil ? "Chatkeep is still reading its connectors." : nil
    }

    public static func signInProblem(_ row: ConnectorRow?, list: GatewayList?) -> String? {
        if let problem = notOurs(row) { return problem }
        guard let connector = row?.gateway else { return selectFirst }
        if connector.auth == .none { return "\(connector.name) needs no sign-in." }
        if list?.keychain == false { return "This Mac has no Keychain Chatkeep can use." }
        return nil
    }

    public static func signOutProblem(_ row: ConnectorRow?) -> String? {
        if let problem = notOurs(row) { return problem }
        guard let connector = row?.gateway else { return selectFirst }
        if connector.auth == .none { return "\(connector.name) needs no sign-in." }
        if connector.state == .signedOut {
            return connector.auth == .key ? "Chatkeep has no key for \(connector.name)." : "Chatkeep is not signed in to \(connector.name)."
        }
        return nil
    }

    public static func chooseToolsProblem(_ row: ConnectorRow?) -> String? {
        if let problem = notOurs(row) { return problem }
        guard let connector = row?.gateway else { return selectFirst }
        guard connector.tools.isEmpty else { return nil }
        if connector.toolsReadAt != nil { return "\(connector.name) has no tools." }
        if connector.auth == .none || connector.state == .ready { return "Chatkeep has not read its tools yet. Choose Refresh." }
        return connector.auth == .key ? "Give Chatkeep its key first, so it can read its tools." : "Sign in first, so Chatkeep can read its tools."
    }

    /// Switch On or Off, Rename and Remove: any connector of the gateway.
    public static func changeProblem(_ row: ConnectorRow?) -> String? {
        notOurs(row)
    }

    public static func copyAddressProblem(_ row: ConnectorRow?) -> String? {
        guard let row else { return selectFirst }
        guard let connector = row.inClaude else { return nil }
        if connector.builtIn || connector.url == nil { return "It has no address." }
        return connector.urlMasked ? "Part of this address is hidden because it may hold a secret. Copy it from the account that has it." : nil
    }

    /// The address Copy Address puts on the clipboard: the whole address of a gateway
    /// connector, as the user typed it.
    public static func copyableAddress(_ row: ConnectorRow?) -> String? {
        switch row {
        case .gateway(let connector)?: connector.url
        case .inClaude(let connector)?: connector.urlMasked || connector.builtIn ? nil : connector.url
        case nil: nil
        }
    }

    public static func refreshProblem(isRefreshing: Bool) -> String? {
        isRefreshing ? "Chatkeep is asking each service for its tools." : nil
    }

    public static func installProblem(_ app: GatewayAppState?) -> String? {
        switch app {
        case nil: "Chatkeep is still reading its connectors."
        case .ready?: "Chatkeep is in the Claude app already."
        case .noDesktopApp?: noDesktopApp
        case .notYet?, .gone?: nil
        }
    }

    /// The name and address Add Connector starts with: those of a connector of Claude
    /// accounts, to bring it into Chatkeep. A hidden address is left for the user to type.
    public static func addPrefill(_ row: ConnectorRow?) -> (name: String, url: String)? {
        guard let connector = row?.inClaude, !connector.builtIn else { return nil }
        return (connector.name, connector.urlMasked ? "" : connector.url ?? "")
    }
}

/// The Address part of the Connectors page: the gateway as one address on this Mac, for Claude
/// Code in a terminal, Cursor and other apps. What it shows, and why an action cannot be used.
public enum GatewayAddressPart {
    public enum Status: Sendable, Hashable {
        /// No address yet, or nothing keeps it answering in the background.
        case off
        /// It answers in the background.
        case on
        /// The background service is there, but nothing answers at the address.
        case notAnswering
    }

    static let reading = "Chatkeep is still reading the address."
    static let takingOver = "Chatkeep is starting the address again."
    public static let unavailable = "Chatkeep cannot keep the address answering on this Mac."
    static let noAddress = "There is no address yet. Turn it on first."

    public static func status(_ state: GatewayAddressState) -> Status {
        guard state.address != nil, state.service.installed else { return .off }
        return state.service.version == nil ? .notAnswering : .on
    }

    /// The chip after the address; `nil` while it is off.
    public static func chip(_ state: GatewayAddressState) -> GatewayChip? {
        switch status(state) {
        case .off:
            nil
        case .on:
            GatewayChip("On", .good, symbol: "checkmark", help: "It answers on this Mac, also after a restart.")
        case .notAnswering:
            GatewayChip(
                "Not answering",
                .failure,
                symbol: "exclamationmark.octagon.fill",
                help: "Chatkeep keeps it on, but nothing answers at it now. When this stays, another program may use its port: choose Change Port… in the More menu."
            )
        }
    }

    /// The address as the page shows it, its key hidden; `nil` without an address.
    public static func shown(_ state: GatewayAddressState) -> String? {
        state.address?.masked
    }

    /// Why a change cannot run now. `busy`: the page itself is starting the address again.
    private static func changeProblem(_ state: GatewayAddressState?, busy: Bool) -> String? {
        guard let state else { return reading }
        if busy { return takingOver }
        return state.service.available ? nil : unavailable
    }

    public static func turnOnProblem(_ state: GatewayAddressState?, busy: Bool) -> String? {
        if let problem = changeProblem(state, busy: busy) { return problem }
        guard let state, status(state) == .off else { return "The address is on already." }
        return nil
    }

    public static func turnOffProblem(_ state: GatewayAddressState?, busy: Bool) -> String? {
        if let problem = changeProblem(state, busy: busy) { return problem }
        return state?.service.installed == true ? nil : "The address is off already."
    }

    public static func newAddressProblem(_ state: GatewayAddressState?, busy: Bool) -> String? {
        if let problem = changeProblem(state, busy: busy) { return problem }
        return state?.address == nil ? noAddress : nil
    }

    /// Change Port also works without an address: it then makes one on that port.
    public static func portProblem(_ state: GatewayAddressState?, busy: Bool) -> String? {
        changeProblem(state, busy: busy)
    }

    public static func copyAddressProblem(_ state: GatewayAddressState?) -> String? {
        guard let state else { return reading }
        return state.address?.url == nil ? noAddress : nil
    }

    public static func copyCommandProblem(_ state: GatewayAddressState?) -> String? {
        guard let state else { return reading }
        return state.claudeCodeCommand == nil ? noAddress : nil
    }

    /// The whole address, key and all, for the clipboard.
    public static func copyableAddress(_ state: GatewayAddressState?) -> String? {
        state?.address?.url
    }

    /// The port Change Port starts with.
    public static func port(_ state: GatewayAddressState?) -> Int {
        state?.address?.port ?? GatewayPortForm.usual
    }

    /// Whether the page starts the address again by itself, so this chatkeep takes over from
    /// another version that answers there now. Only once per run of the app, so a failure never
    /// makes it try again and again.
    public static func takesOver(_ state: GatewayAddressState, alreadyTried: Bool) -> Bool {
        guard !alreadyTried, state.service.available, state.service.installed, let version = state.service.version else { return false }
        return version != state.service.thisVersion
    }
}
