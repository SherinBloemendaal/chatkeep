import Foundation

/// The part of the Claude desktop app a row of the activity list is about.
public enum ActivityPart: String, Sendable, Hashable, CaseIterable, Identifiable {
    case chats
    case tasks
    case environments
    case connectors
    case plugins

    public var id: Self { self }

    /// The part as the sidebar and the filter name it: `Scheduled tasks`.
    public var title: String {
        switch self {
        case .chats: "Chats"
        case .tasks: "Scheduled tasks"
        case .environments: "Environments"
        case .connectors: "Connectors"
        case .plugins: "Plugins"
        }
    }

    /// One of it, for the Part column: `Task`.
    public var label: String {
        switch self {
        case .chats: "Chat"
        case .tasks: "Task"
        case .environments: "Environment"
        case .connectors: "Connector"
        case .plugins: "Plugin"
        }
    }

    /// The word the tool writes in the `kind` of a log row for this part.
    public var kind: String {
        switch self {
        case .chats: SyncKind.chat.rawValue
        case .tasks: SyncKind.task.rawValue
        case .environments: SyncKind.environment.rawValue
        case .connectors: "connector"
        case .plugins: "plugin"
        }
    }

    /// The part of a kind; `nil` for a kind this app does not know.
    public init?(kind: SyncKind) {
        guard let part = Self.allCases.first(where: { $0.kind == kind.rawValue }) else { return nil }
        self = part
    }
}

/// What the activity list shows: every row, or the rows of one part.
public enum ActivityFilter: Sendable, Hashable, CaseIterable, Identifiable {
    case all
    case part(ActivityPart)

    public static var allCases: [ActivityFilter] {
        [.all] + ActivityPart.allCases.map(Self.part)
    }

    public var id: String {
        switch self {
        case .all: "all"
        case .part(let part): part.rawValue
        }
    }

    public var title: String {
        switch self {
        case .all: "All"
        case .part(let part): part.title
        }
    }

    /// Whether a row shows. A row of a kind this app does not know, or of no kind, shows under
    /// All only.
    public func includes(_ entry: SyncLog.Entry) -> Bool {
        switch self {
        case .all: true
        case .part(let part): entry.part == part
        }
    }

    /// The rows that show, newest first, as the list shows them.
    public func rows(_ log: SyncLog) -> [SyncLog.Entry] {
        log.entries.reversed().filter(includes)
    }

    /// What an empty list says.
    public var emptyTitle: String {
        switch self {
        case .all: "No activity yet"
        case .part(.chats): "No chat activity"
        case .part(.tasks): "No scheduled task activity"
        case .part(.environments): "No environment activity"
        case .part(.connectors): "No connector activity"
        case .part(.plugins): "No plugin activity"
        }
    }

    public var emptyText: String {
        switch self {
        case .all: "What Chatkeep changes in your accounts is listed here."
        case .part(.chats): "No chat was added, updated or removed yet."
        case .part(.tasks): "No scheduled task was added, updated or removed yet."
        case .part(.environments): "No environment was added, updated or removed yet."
        case .part(.connectors): "Nothing was made local or removed yet."
        case .part(.plugins): "Nothing was installed or removed yet."
        }
    }
}

extension SyncLog.Entry {
    /// The part this row is about, from the kind it shows; `nil` for a note about no one kind
    /// and for a kind this app does not know.
    public var part: ActivityPart? {
        shownKind.flatMap(ActivityPart.init(kind:))
    }
}
