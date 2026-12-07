import Foundation

/// `claude gateway log`: the requests that reached the gateway's address, newest first. The log
/// never holds the key, what was asked or what was answered.
public struct GatewayTrafficLog: Codable, Sendable, Hashable, ResultPayload {
    public struct Entry: Codable, Sendable, Hashable {
        /// What the request was.
        public enum Kind: TolerantValue {
            /// A tool of a connector was used.
            case call
            /// The app read the list of tools.
            case list
            /// The app started talking to the address.
            case start
            /// The address refused the request before it reached a connector.
            case refused
            /// Anything else.
            case other
            /// A word this app does not know yet. It is shown as `other`.
            case unknown(String)

            public static let known: [Self] = [.call, .list, .start, .refused, .other]

            public var rawValue: String {
                switch self {
                case .call: "call"
                case .list: "list"
                case .start: "start"
                case .refused: "refused"
                case .other: "other"
                case .unknown(let raw): raw
                }
            }

            /// The kind as the screen treats it: a word this app does not know is `other`.
            public var shown: Self {
                if case .unknown = self { return .other }
                return self
            }
        }

        /// The connector a request was about.
        public struct Connector: Codable, Sendable, Hashable {
            public var key: String
            public var name: String

            public init(key: String, name: String) {
                self.key = key
                self.name = name
            }
        }

        public var at: Date?
        public var kind: Kind
        /// The app that sent it, as it named itself (`claude-code 2.1.0`); `nil` when it did not.
        public var client: String?
        public var connector: Connector?
        /// For a `call`: the tool's name on the server.
        public var tool: String?
        public var ok: Bool
        /// Why it did not work, as a snake_case word; `nil` when it worked.
        public var reason: String?
        public var durationMs: Int?
        /// The HTTP status the address answered with.
        public var status: Int?

        public init(
            at: Date?,
            kind: Kind,
            client: String? = nil,
            connector: Connector? = nil,
            tool: String? = nil,
            ok: Bool,
            reason: String? = nil,
            durationMs: Int? = nil,
            status: Int? = nil
        ) {
            self.at = at
            self.kind = kind
            self.client = client
            self.connector = connector
            self.tool = tool
            self.ok = ok
            self.reason = reason
            self.durationMs = durationMs
            self.status = status
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            at = try container.decodeIfPresent(Date.self, forKey: .at)
            kind = try container.decodeIfPresent(Kind.self, forKey: .kind) ?? .other
            client = try container.decodeIfPresent(String.self, forKey: .client)
            connector = try container.decodeIfPresent(Connector.self, forKey: .connector)
            tool = try container.decodeIfPresent(String.self, forKey: .tool)
            ok = try container.decode(Bool.self, forKey: .ok)
            reason = try container.decodeIfPresent(String.self, forKey: .reason)
            durationMs = try container.decodeIfPresent(Int.self, forKey: .durationMs)
            status = try container.decodeIfPresent(Int.self, forKey: .status)
        }
    }

    /// The file the log is kept in.
    public var path: String
    /// How many requests the whole log holds, also when a filter leaves some out.
    public var total: Int
    /// How many of them are in `entries`.
    public var shown: Int
    public var entries: [Entry]

    public init(path: String, total: Int, shown: Int, entries: [Entry]) {
        self.path = path
        self.total = total
        self.shown = shown
        self.entries = entries
    }

    private enum CodingKeys: String, CodingKey {
        case path
        case total
        case shown
        case entries
    }

    /// Rows are read one by one: a row this app cannot read is skipped instead of hiding the
    /// whole log.
    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        path = try container.decode(String.self, forKey: .path)
        total = try container.decode(Int.self, forKey: .total)
        var rows = try container.nestedUnkeyedContainer(forKey: .entries)
        var entries: [Entry] = []
        while !rows.isAtEnd {
            if let entry = try? rows.decode(Entry.self) {
                entries.append(entry)
            } else {
                _ = try rows.decode(Skipped.self)
            }
        }
        self.entries = entries
        shown = try container.decodeIfPresent(Int.self, forKey: .shown) ?? entries.count
    }

    private struct Skipped: Decodable {
        init(from decoder: any Decoder) throws {}
    }
}
