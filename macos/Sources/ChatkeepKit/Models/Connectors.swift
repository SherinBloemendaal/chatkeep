import Foundation

/// One organization of one desktop app account, in the connector and plugin overviews.
public struct ConnectorAccount: Codable, Sendable, Hashable, Identifiable {
    public var account: String
    public var organization: String
    /// The name of the organization, when the tool knows it; `nil` from an older tool too.
    public var organizationName: String? = nil
    /// `account/organization`.
    public var member: String
    /// Its name, else its e-mail address, else the start of its id.
    public var label: String
    public var name: String?
    public var email: String?
    public var fullName: String? = nil
    /// Whether the desktop app is signed in with this account now.
    public var signedIn: Bool
    /// Whether what it lacks can be told: its newest chat that lists connectors is recent, or
    /// (for plugins) the app keeps a plugin list for it.
    public var known: Bool
    /// The last activity of that newest chat, or when the app last refreshed its plugins.
    public var seenAt: Date?
    /// How many chat records its connectors were put together from.
    public var records: Int?

    public var id: String { member }
}

/// Whether an account has a connector or a plugin.
public enum Presence: Sendable, Hashable {
    case has
    /// Its list is known and does not hold it.
    case missing
    /// No list was found for the account.
    case unknown
    /// The row is not something an account can lack: it comes with accounts, or it is local only.
    case notApplicable

    /// The same, for the Accounts column and the strip under a table.
    public var mark: AccountMark? {
        switch self {
        case .has: .has
        case .missing: .missing
        case .unknown: .unknown
        case .notApplicable: nil
        }
    }
}

/// Where a local server is set up.
public enum LocalServerSource: TolerantValue {
    /// Claude Code, in a terminal and in the Code tab: the only kind chatkeep adds and removes.
    case claudeCode
    /// The settings file of the desktop app.
    case desktopConfig
    /// An extension installed in the desktop app.
    case `extension`
    case unknown(String)

    public static let known: [Self] = [.claudeCode, .desktopConfig, .extension]

    public var rawValue: String {
        switch self {
        case .claudeCode: "claude_code"
        case .desktopConfig: "desktop_config"
        case .extension: "extension"
        case .unknown(let raw): raw
        }
    }
}

/// `claude connectors ls`.
public struct ConnectorList: Codable, Sendable, Hashable, ResultPayload {
    public var accounts: [ConnectorAccount]
    public var connectors: [Connector]
    /// The `claude` command the changes go through; `nil` when there is none.
    public var claudeCommand: String?
}

/// A connector of one or more accounts, a server that is local on this Mac, or both.
public struct Connector: Codable, Sendable, Hashable, Identifiable {
    public struct Holder: Codable, Sendable, Hashable {
        public var member: String
        /// The name this account gave it.
        public var name: String
        public var uuid: String
        /// The newest chat of the account that had it.
        public var seenAt: Date?
    }

    public struct Local: Codable, Sendable, Hashable {
        public var name: String
        public var source: LocalServerSource
        /// `http`, `sse` or `stdio`.
        public var transport: String
        public var removable: Bool
    }

    public var key: String
    public var name: String
    /// The address, without anything that could be a secret.
    public var url: String?
    /// Whether `url` leaves a part out, so it is not the address to connect to.
    public var urlMasked: Bool
    /// Anthropic runs it; it comes with the account.
    public var builtIn: Bool
    public var accounts: [Holder]
    public var missingIn: [String]
    /// The accounts that have it as a connector while it is also local in Claude Code.
    public var duplicateIn: [String]
    public var local: [Local]
    public var suggestedName: String
    public var canMakeLocal: Bool
    public var makeLocalBlocked: String?
    /// Whether the user has to type the address to make it local.
    public var needsUrl: Bool
    public var canRemoveLocal: Bool
    public var removeLocalBlocked: String?

    public var id: String { key }

    /// When `account` last had it in a chat, as far as the records say.
    public func lastSeen(in account: ConnectorAccount) -> Date? {
        accounts.first { $0.member == account.member }?.seenAt
    }

    public func presence(in account: ConnectorAccount) -> Presence {
        if accounts.contains(where: { $0.member == account.member }) { return .has }
        if builtIn || accounts.isEmpty { return .notApplicable }
        if !account.known { return .unknown }
        return missingIn.contains(account.member) ? .missing : .notApplicable
    }

    /// The servers of this row chatkeep can take out of Claude Code, each under its own name.
    /// Two servers can share an address, so a removal names the server, never the row.
    public var removableServers: [Local] {
        local.filter { $0.source == .claudeCode && $0.removable }
    }

    /// The server Claude Code has for it, the one that works under every account there.
    public var inClaudeCode: Local? {
        local.first { $0.source == .claudeCode }
    }

    /// Where it comes from, for the From column.
    public enum Origin: Sendable, Hashable {
        /// Anthropic runs it; it comes with the account.
        case anthropic
        /// An account added it as a custom connector.
        case custom
        /// Set up in the Claude app itself: its settings file or an extension.
        case desktopApp
        /// Only a server in Claude Code on this Mac.
        case server

        public var title: String {
            switch self {
            case .anthropic: "Anthropic"
            case .custom: "Custom"
            case .desktopApp: "Desktop app"
            case .server: "Server"
            }
        }
    }

    public var origin: Origin {
        if builtIn { return .anthropic }
        if !accounts.isEmpty { return .custom }
        if local.contains(where: { $0.source == .desktopConfig || $0.source == .extension }) { return .desktopApp }
        return .server
    }

    /// Whether an account whose connectors are known lacks it.
    public var isMissingSomewhere: Bool { !missingIn.isEmpty }
}

/// Where a plugin can be installed from.
public enum PluginSource: TolerantValue {
    /// The marketplace it comes from.
    case upstream
    /// The copy the desktop app keeps on this Mac.
    case cached
    case unknown(String)

    public static let known: [Self] = [.upstream, .cached]

    public var rawValue: String {
        switch self {
        case .upstream: "upstream"
        case .cached: "cached"
        case .unknown(let raw): raw
        }
    }
}

/// `claude plugins ls`.
public struct PluginList: Codable, Sendable, Hashable, ResultPayload {
    public struct Skills: Codable, Sendable, Hashable {
        public struct Account: Codable, Sendable, Hashable {
            public var member: String
            public var total: Int
            /// The ones the user or the organization made.
            public var own: [String]
        }

        /// Skills in `~/.claude/skills`: local, for every account.
        public var local: Int
        public var accounts: [Account]
    }

    public var accounts: [ConnectorAccount]
    public var plugins: [Plugin]
    public var skills: Skills
    public var claudeCommand: String?
}

/// A plugin of one or more accounts, one installed on this Mac, or both.
public struct Plugin: Codable, Sendable, Hashable, Identifiable {
    public struct Holder: Codable, Sendable, Hashable {
        public var member: String
        public var enabled: Bool?
        /// Whether the app keeps a copy of it on this Mac.
        public var cached: Bool
    }

    public struct Local: Codable, Sendable, Hashable {
        /// `name@marketplace`, as Claude Code names it.
        public var id: String
        public var marketplace: String
        public var version: String?
        public var enabled: Bool
    }

    public var key: String
    public var name: String
    /// The name it gets in Claude Code, when chatkeep can tell.
    public var installName: String?
    public var title: String
    public var marketplace: String?
    /// How the account got it, in the app's own word, such as `account_uploads`.
    public var kind: String?
    public var upstreamUrl: String?
    public var accounts: [Holder]
    public var missingIn: [String]
    public var local: Local?
    /// Where it can be installed from; the first one is used when the user does not choose.
    public var sources: [PluginSource]
    public var canMakeLocal: Bool
    public var makeLocalBlocked: String?
    public var canRemoveLocal: Bool
    public var removeLocalBlocked: String?

    public var id: String { key }

    public func presence(in account: ConnectorAccount) -> Presence {
        if accounts.contains(where: { $0.member == account.member }) { return .has }
        if accounts.isEmpty { return .notApplicable }
        if !account.known { return .unknown }
        return missingIn.contains(account.member) ? .missing : .notApplicable
    }

    /// Whether an account uploaded it itself, so it has no marketplace to install from.
    public var isUploaded: Bool { kind == "account_uploads" }

    /// Whether an account whose plugins are known lacks it.
    public var isMissingSomewhere: Bool { !missingIn.isEmpty }
}

extension ConnectorList {
    /// How many connectors an account lacks while another has them.
    public var notInEveryAccount: Int { connectors.count { $0.isMissingSomewhere } }

    /// The accounts whose connectors cannot be told: no recent chat of theirs is on this Mac.
    public var unknownAccounts: [ConnectorAccount] { accounts.filter { !$0.known } }
}

extension PluginList {
    /// How many plugins an account lacks while another has them.
    public var notInEveryAccount: Int { plugins.count { $0.isMissingSomewhere } }
}

/// `claude connectors todo` and `claude plugins todo`: what to change in Claude itself.
public struct TodoList: Codable, Sendable, Hashable, ResultPayload {
    public enum Action: TolerantValue {
        case add
        case remove
        case unknown(String)

        public static let known: [Self] = [.add, .remove]

        public var rawValue: String {
            switch self {
            case .add: "add"
            case .remove: "remove"
            case .unknown(let raw): raw
            }
        }
    }

    public enum Kind: TolerantValue {
        case connector
        case plugin
        case unknown(String)

        public static let known: [Self] = [.connector, .plugin]

        public var rawValue: String {
            switch self {
            case .connector: "connector"
            case .plugin: "plugin"
            case .unknown(let raw): raw
            }
        }
    }

    public struct Item: Codable, Sendable, Hashable {
        public var action: Action
        public var kind: Kind
        public var name: String
        /// The address to copy: of the connector, or of the plugin's marketplace.
        public var url: String?
        /// Whether `url` leaves a part out, so it cannot be pasted as it is.
        public var urlMasked: Bool
        public var reason: String
        /// Where to click once the page is open.
        public var steps: String
        public var webUrl: String
        public var appUrl: String

        /// The address when it is whole, so it can be pasted into Claude.
        public var copyableURL: String? { urlMasked ? nil : url }
    }

    public struct Account: Codable, Sendable, Hashable, Identifiable {
        public var account: String
        public var organization: String
        public var member: String
        public var label: String
        public var signedIn: Bool
        public var items: [Item]

        public var id: String { member }
    }

    public var accounts: [Account]
    /// Accounts no list was found for, so nothing could be checked.
    public var unknownAccounts: [String]

    public init(accounts: [Account] = [], unknownAccounts: [String] = []) {
        self.accounts = accounts
        self.unknownAccounts = unknownAccounts
    }

    /// Both lists as one: the items of an account together, connectors before plugins. An
    /// account counts as unknown only for the kind it is unknown in, so the two stay apart.
    public func merging(_ other: TodoList) -> TodoList {
        var merged = accounts
        for account in other.accounts {
            if let index = merged.firstIndex(where: { $0.member == account.member }) {
                merged[index].items += account.items
            } else {
                merged.append(account)
            }
        }
        let unknown = unknownAccounts + other.unknownAccounts.filter { !unknownAccounts.contains($0) }
        return TodoList(accounts: merged, unknownAccounts: unknown)
    }

    /// The accounts that have something to do.
    public var open: [Account] { accounts.filter { !$0.items.isEmpty } }

    public var count: Int { accounts.reduce(0) { $0 + $1.items.count } }
}

/// `claude connectors make-local` and `remove-local`: the report and what it ran.
public struct ConnectorReport: Sendable, Hashable, Decodable, ReportPayload {
    public var report: Report
    /// The name of the server in Claude Code.
    public var localName: String
    /// What Claude Code is asked to do; `nil` when there is nothing to do.
    public var command: String?
    /// Every account on this Mac the change reaches, by label.
    public var affectedAccounts: [String]
    /// What the user does next, after a run that made something local.
    public var nextStep: String?
    /// The `claude` program that runs it, shown before the user confirms.
    public var claudeCommand: String?

    private enum CodingKeys: String, CodingKey {
        case localName
        case command
        case affectedAccounts
        case nextStep
        case claudeCommand
    }

    public init(from decoder: any Decoder) throws {
        report = try Report(from: decoder)
        let container = try decoder.container(keyedBy: CodingKeys.self)
        localName = try container.decode(String.self, forKey: .localName)
        command = try container.decodeIfPresent(String.self, forKey: .command)
        affectedAccounts = try container.decode([String].self, forKey: .affectedAccounts)
        nextStep = try container.decodeIfPresent(String.self, forKey: .nextStep)
        claudeCommand = try container.decodeIfPresent(String.self, forKey: .claudeCommand)
    }
}

/// `claude plugins make-local` and `remove-local`: the report and what it ran.
public struct PluginReport: Sendable, Hashable, Decodable, ReportPayload {
    public var report: Report
    public var plugin: String
    public var commands: [String]
    /// Where it is installed from; `nil` for a removal.
    public var source: PluginSource?
    public var affectedAccounts: [String]
    /// The `claude` program that runs it, shown before the user confirms.
    public var claudeCommand: String?

    private enum CodingKeys: String, CodingKey {
        case plugin
        case commands
        case source
        case affectedAccounts
        case claudeCommand
    }

    public init(from decoder: any Decoder) throws {
        report = try Report(from: decoder)
        let container = try decoder.container(keyedBy: CodingKeys.self)
        plugin = try container.decode(String.self, forKey: .plugin)
        commands = try container.decode([String].self, forKey: .commands)
        source = try container.decodeIfPresent(PluginSource.self, forKey: .source)
        affectedAccounts = try container.decode([String].self, forKey: .affectedAccounts)
        claudeCommand = try container.decodeIfPresent(String.self, forKey: .claudeCommand)
    }
}

/// The title of a menu item. A menu cannot show a tooltip on an item that is switched off, so
/// such an item says in its own title why it cannot be chosen.
public enum MenuTitle {
    /// `title` when `problem` is `nil`, else the title without its ellipsis, a colon and the
    /// reason as it is written, without its last full stop:
    /// `Make Local: Already local as plane`.
    public static func make(_ title: String, unavailable problem: String?) -> String {
        guard let problem, !problem.isEmpty else { return title }
        var base = title
        if base.hasSuffix("…") { base.removeLast() }
        var reason = problem
        if reason.hasSuffix(".") { reason.removeLast() }
        return "\(base): \(reason)"
    }
}

/// The pages of Claude where connectors and account plugins are changed. chatkeep cannot change
/// them itself, so it opens the page.
public enum ClaudeSettingsPage: Sendable, Hashable, CaseIterable {
    case connectors
    case plugins

    private var path: String {
        switch self {
        case .connectors: "/customize/connectors"
        case .plugins: "/customize/plugins"
        }
    }

    /// The page in a browser.
    public var webURL: URL { URL(string: "https://claude.ai\(path)")! }

    /// The same page in the desktop app.
    public var appURL: URL { URL(string: "claude://claude.ai\(path)")! }
}

extension TodoList.Item {
    /// The page in a browser. Only a link to claude.ai is opened, whatever the tool wrote.
    public var webLink: URL? {
        guard let link = URL(string: webUrl), link.scheme == "https", link.host() == "claude.ai" else { return nil }
        return link
    }

    /// The page in the desktop app. Only a link the Claude app takes is opened.
    public var appLink: URL? {
        guard let link = URL(string: appUrl), link.scheme == "claude", link.host() == "claude.ai" else { return nil }
        return link
    }

    /// What to do, with the name: `Add connector “Sentry”`, `Install plugin “spark”`.
    public var title: String {
        let what = switch (action, kind) {
        case (.add, .plugin): "Install plugin"
        case (.remove, .plugin): "Uninstall plugin"
        default: verb
        }
        return "\(what) \u{201C}\(name)\u{201D}"
    }

    /// The copy button of the step: the connector's address, or the marketplace of a plugin.
    public var copyAddressTitle: String {
        kind == .plugin ? "Copy Marketplace Address" : "Copy Address"
    }

    /// `Add connector`, `Remove plugin`: what to do, before the name.
    public var verb: String {
        let action = switch action {
        case .add: "Add"
        case .remove: "Remove"
        case .unknown(let raw): raw.capitalized
        }
        return "\(action) \(kind.rawValue)"
    }
}

/// The name a local server may get in Claude Code: letters, digits, `-` and `_`, and no dash
/// in front, so it is never read as a flag.
public enum LocalServerName {
    public static func isValid(_ name: String) -> Bool {
        !name.isEmpty && !name.hasPrefix("-") && name.unicodeScalars.allSatisfy { scalar in
            scalar.isASCII && (CharacterSet.alphanumerics.contains(scalar) || scalar == "-" || scalar == "_")
        }
    }
}
