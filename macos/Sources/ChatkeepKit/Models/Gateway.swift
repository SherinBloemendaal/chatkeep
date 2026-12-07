import Foundation

/// How a gateway connector signs in.
public enum GatewayAuth: TolerantValue {
    /// Chatkeep signs in in the browser.
    case oauth
    /// A key the user gave, sent as a bearer token.
    case key
    /// It needs no sign-in.
    case none
    case unknown(String)

    public static let known: [Self] = [.oauth, .key, .none]

    public var rawValue: String {
        switch self {
        case .oauth: "oauth"
        case .key: "key"
        case .none: "none"
        case .unknown(let raw): raw
        }
    }
}

/// Whether a gateway connector can be used.
public enum GatewayState: TolerantValue {
    /// Signed in, holding a key, or needing neither.
    case ready
    /// Never signed in, or signed out.
    case signedOut
    /// The sign-in ran out and could not be renewed, or the server refused it.
    case signInAgain
    case unknown(String)

    public static let known: [Self] = [.ready, .signedOut, .signInAgain]

    public var rawValue: String {
        switch self {
        case .ready: "ready"
        case .signedOut: "signed_out"
        case .signInAgain: "sign_in_again"
        case .unknown(let raw): raw
        }
    }
}

/// The entry `Chatkeep` in the Claude app's settings.
public struct GatewayApp: Codable, Sendable, Hashable {
    /// The app's `claude_desktop_config.json`; `nil` when the desktop app was not found.
    public var configPath: String?
    public var installed: Bool
    /// Whether the entry starts this very chatkeep.
    public var pointsHere: Bool
    /// The program the entry starts.
    public var command: String?
    /// This chatkeep, as `install` writes it.
    public var binary: String?
    public var args: [String]

    public init(configPath: String?, installed: Bool, pointsHere: Bool, command: String? = nil, binary: String? = nil, args: [String] = ["claude", "gateway", "serve"]) {
        self.configPath = configPath
        self.installed = installed
        self.pointsHere = pointsHere
        self.command = command
        self.binary = binary
        self.args = args
    }
}

/// One connector of the gateway: a remote MCP server Chatkeep signs in to and hands on to Claude.
public struct GatewayConnector: Codable, Sendable, Hashable, Identifiable {
    public struct Tool: Codable, Sendable, Hashable, Identifiable {
        /// Its name on the server: what `tools --only` takes.
        public var name: String
        /// Its name in Claude: `<prefix>__<tool>`.
        public var exposedName: String
        public var title: String?
        public var description: String?
        public var enabled: Bool

        public var id: String { name }

        public init(name: String, exposedName: String, title: String? = nil, description: String? = nil, enabled: Bool) {
            self.name = name
            self.exposedName = exposedName
            self.title = title
            self.description = description
            self.enabled = enabled
        }
    }

    /// The last thing that went wrong, in one plain sentence.
    public struct LastError: Codable, Sendable, Hashable {
        public var at: Date?
        /// The reason word of the failure, as in `GatewayRefusal`; `nil` from an older chatkeep.
        public var reason: String?
        public var message: String

        public init(at: Date?, reason: String? = nil, message: String) {
            self.at = at
            self.reason = reason
            self.message = message
        }
    }

    /// Public values of the registration at a sign-in service.
    public struct SignIn: Codable, Sendable, Hashable {
        public var issuer: String
        public var clientId: String
        public var scopes: [String]
        public var resource: String?
        public var tokenEndpoint: String
        /// Whether the last sign-in renews by itself; `nil` before the first sign-in.
        public var renewable: Bool?
    }

    /// An account that connects the same address itself, in Claude, so it sees its tools twice.
    public struct AlsoIn: Codable, Sendable, Hashable {
        /// `account/organization`.
        public var member: String
        public var label: String
        /// The name that account gave it.
        public var name: String

        public init(member: String, label: String, name: String) {
            self.member = member
            self.label = label
            self.name = name
        }
    }

    /// Stable: made from the name when it was added. What every command takes.
    public var key: String
    public var name: String
    /// The whole address, as the user typed it. It may hold a secret: shown only as `urlShown`.
    public var url: String
    /// The address with every part that could be a secret left out.
    public var urlShown: String
    public var urlMasked: Bool
    /// What its tool names start with in Claude.
    public var prefix: String
    public var auth: GatewayAuth
    public var state: GatewayState
    /// Whether the user has it on.
    public var enabled: Bool
    /// Whether Claude gets its tools now.
    public var listed: Bool
    public var addedAt: Date?
    public var toolsTotal: Int
    public var toolsEnabled: Int
    /// When the server was last asked for its tools; `nil`: never.
    public var toolsReadAt: Date?
    public var tools: [Tool]
    public var lastError: LastError?
    public var signIn: SignIn?
    public var alsoInClaude: [AlsoIn]

    public var id: String { key }
}

/// `claude gateway ls`.
public struct GatewayList: Codable, Sendable, Hashable, ResultPayload {
    /// Chatkeep's list of gateway connectors. It holds no secret.
    public var storePath: String
    /// Whether this system can keep sign-ins.
    public var keychain: Bool
    public var app: GatewayApp
    public var connectors: [GatewayConnector]
}

/// `claude gateway refresh`: one entry per connector that was asked for its tools.
public struct GatewayRefresh: Codable, Sendable, Hashable, ResultPayload {
    public struct Entry: Codable, Sendable, Hashable {
        public var key: String
        public var name: String
        /// Whether it answered.
        public var ok: Bool
        public var toolsTotal: Int?
        /// One plain sentence.
        public var error: String?
        /// The reason word of the failure, as in `GatewayRefusal`.
        public var reason: String?

        public init(key: String, name: String, ok: Bool, toolsTotal: Int? = nil, error: String? = nil, reason: String? = nil) {
            self.key = key
            self.name = name
            self.ok = ok
            self.toolsTotal = toolsTotal
            self.error = error
            self.reason = reason
        }
    }

    public var connectors: [Entry]
}

/// A gateway write about one connector: the report and the connector as it is afterwards.
public struct GatewayReport: Sendable, Hashable, Decodable, ReportPayload {
    /// What `sign-in` found and got.
    public struct Authorization: Codable, Sendable, Hashable {
        public var issuer: String
        public var scopes: [String]
        public var reusedRegistration: Bool
        /// Whether the sign-in renews by itself; `nil` in a dry run.
        public var renewable: Bool?
    }

    public var report: Report
    /// `nil` after `remove`.
    public var connector: GatewayConnector?
    /// After `add`: sign in, or give a key. `nil` when it is ready.
    public var nextStep: String?
    /// Only from `sign-in`.
    public var authorization: Authorization?

    private enum CodingKeys: String, CodingKey {
        case connector
        case nextStep
        case authorization
    }

    public init(from decoder: any Decoder) throws {
        report = try Report(from: decoder)
        let container = try decoder.container(keyedBy: CodingKeys.self)
        connector = try container.decodeIfPresent(GatewayConnector.self, forKey: .connector)
        nextStep = try container.decodeIfPresent(String.self, forKey: .nextStep)
        authorization = try container.decodeIfPresent(Authorization.self, forKey: .authorization)
    }
}

/// `claude gateway install` and `uninstall`: the report and the entry in the Claude app afterwards.
public struct GatewayAppReport: Sendable, Hashable, Decodable, ReportPayload {
    public var report: Report
    public var app: GatewayApp
    /// Where the old settings were copied; `nil` when nothing was written.
    public var backupPath: String?
    /// Quit and open the Claude app again; `nil` in a dry run and when nothing changed.
    public var nextStep: String?

    private enum CodingKeys: String, CodingKey {
        case app
        case backupPath
        case nextStep
    }

    public init(from decoder: any Decoder) throws {
        report = try Report(from: decoder)
        let container = try decoder.container(keyedBy: CodingKeys.self)
        app = try container.decode(GatewayApp.self, forKey: .app)
        backupPath = try container.decodeIfPresent(String.self, forKey: .backupPath)
        nextStep = try container.decodeIfPresent(String.self, forKey: .nextStep)
    }
}

/// Why a gateway command was refused, by the stable `error.reason` (or the `reason` of a refresh
/// entry). A word this app does not know is `other`: the tool's own sentence shows.
public enum GatewayRefusal: Sendable, Hashable {
    case unknownConnector
    case badAddress
    case badName
    case nameTaken
    case duplicateAddress
    /// The server, or its sign-in service, does not answer.
    case unreachable
    /// The server answered with an error, or not like an MCP server.
    case badAnswer
    /// The server offers no sign-in Chatkeep can do by itself: it needs a key.
    case noSignIn
    case signInRefused
    case signInFailed
    case signInTimeout
    case keyRefused
    /// The key has spaces or line breaks, or is too long.
    case badKey
    /// The connector is not signed in, or its sign-in ran out and could not be renewed.
    case signInNeeded
    case unknownTool
    case noDesktopApp
    case configUnreadable
    /// The Keychain cannot be used: in a refresh on a Mac, a Keychain that refuses.
    case keychainUnavailable
    case other

    public init(reason: String?) {
        self = switch reason {
        case "unknown_connector": .unknownConnector
        case "bad_address": .badAddress
        case "bad_name": .badName
        case "name_taken": .nameTaken
        case "duplicate_address": .duplicateAddress
        case "unreachable": .unreachable
        case "bad_answer": .badAnswer
        case "no_sign_in": .noSignIn
        case "sign_in_refused": .signInRefused
        case "sign_in_failed": .signInFailed
        case "sign_in_timeout": .signInTimeout
        case "key_refused": .keyRefused
        case "bad_key": .badKey
        case "sign_in_needed": .signInNeeded
        case "unknown_tool": .unknownTool
        case "no_desktop_app": .noDesktopApp
        case "config_unreadable": .configUnreadable
        case "keychain_unavailable": .keychainUnavailable
        default: .other
        }
    }

    public init(_ error: ChatkeepError) {
        self.init(reason: error.kind == .failed ? error.reason : nil)
    }
}
