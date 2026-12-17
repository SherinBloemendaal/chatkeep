import Foundation

/// `claude sync items`: every chat, scheduled task and environment any account of a sync profile
/// lists, with how each account holds it and where it stands. One screen per kind, with the
/// accounts counted in one column.
public struct SyncItems: Codable, Sendable, Hashable, ResultPayload {
    /// The three lists of a profile, each with a screen of its own.
    public enum Part: String, Sendable, Hashable, CaseIterable {
        case chats
        case tasks
        case environments

        /// The noun for `count` items: `1 chat`, `2 scheduled tasks`.
        public func counted(_ count: Int) -> String {
            switch self {
            case .chats: count == 1 ? "1 chat" : "\(count) chats"
            case .tasks: count == 1 ? "1 scheduled task" : "\(count) scheduled tasks"
            case .environments: count == 1 ? "1 environment" : "\(count) environments"
            }
        }

        /// The plural noun without a count, for a sentence: `chats`.
        public var plural: String {
            switch self {
            case .chats: "chats"
            case .tasks: "scheduled tasks"
            case .environments: "environments"
            }
        }
    }

    /// Where an item stands.
    public enum Status: TolerantValue {
        /// A sync has nothing to do.
        case inSync
        /// The next sync changes it.
        case ready
        /// A change for it waits for the Claude app; `waits` says why.
        case waits
        /// It waits for the user's decision.
        case toDecide
        /// An environment whose versions the user keeps apart.
        case keptApart
        /// The accounts do not hold it alike, and the sync leaves it as it is.
        case leftAlone
        /// A word this app does not know yet, as the tool wrote it.
        case unknown(String)

        public static let known: [Self] = [.inSync, .ready, .waits, .toDecide, .keptApart, .leftAlone]

        public var rawValue: String {
            switch self {
            case .inSync: "in_sync"
            case .ready: "ready"
            case .waits: "waits"
            case .toDecide: "to_decide"
            case .keptApart: "kept_apart"
            case .leftAlone: "left_alone"
            case .unknown(let raw): raw
            }
        }

        /// The words in the Status column. A word this app does not know shows as written.
        public var title: String {
            switch self {
            case .inSync: "In sync"
            case .ready: "Ready"
            case .waits: "Waits"
            case .toDecide: "To decide"
            case .keptApart: "Kept apart"
            case .leftAlone: "Left alone"
            case .unknown(let raw): raw
            }
        }

        /// Where the rows of this status go in the table: what needs the user first, then what
        /// waits, then the rest.
        public var rank: Int {
            switch self {
            case .toDecide: 0
            case .waits: 1
            case .ready: 2
            case .unknown: 3
            case .leftAlone: 4
            case .keptApart: 5
            case .inSync: 6
            }
        }
    }

    /// One account's hold on an item.
    public struct Holding: Codable, Sendable, Hashable {
        public enum State: TolerantValue {
            case listed
            /// It does not list it.
            case missing
            /// It holds another version than the one shown: an environment, or a scheduled task
            /// whose copy the sync leaves as it is.
            case differs
            /// A task: the account runs the Claude app's own import of it under another id.
            case imported
            /// Its list cannot be read. The tool writes `unknown`.
            case unreadable
            /// A word this app does not know yet, as the tool wrote it.
            case other(String)

            public static let known: [Self] = [.listed, .missing, .differs, .imported, .unreadable]

            public static func unknown(_ raw: String) -> Self { .other(raw) }

            public var rawValue: String {
                switch self {
                case .listed: "listed"
                case .missing: "missing"
                case .differs: "differs"
                case .imported: "imported"
                case .unreadable: "unknown"
                case .other(let raw): raw
                }
            }
        }

        /// The `account/organization`.
        public var account: String
        public var state: State
        /// Tasks only: whether this account's copy is switched on. Missing when it does not list it.
        public var enabled: Bool?
        /// Tasks only: this account's copy moved to the cloud, so the sync keeps it off there.
        public var cloudLinked: Bool

        public init(account: String, state: State, enabled: Bool? = nil, cloudLinked: Bool = false) {
            self.account = account
            self.state = state
            self.enabled = enabled
            self.cloudLinked = cloudLinked
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            account = try container.decode(String.self, forKey: .account)
            state = try container.decode(State.self, forKey: .state)
            enabled = try container.decodeIfPresent(Bool.self, forKey: .enabled)
            // Chats and environments carry no task fields.
            cloudLinked = try container.decodeIfPresent(Bool.self, forKey: .cloudLinked) ?? false
        }
    }

    /// When a scheduled task runs, as its list has it.
    public struct Schedule: Codable, Sendable, Hashable {
        public var cron: String?
        public var fireAt: Date?

        public init(cron: String? = nil, fireAt: Date? = nil) {
            self.cron = cron
            self.fireAt = fireAt
        }
    }

    public struct Item: Codable, Sendable, Hashable {
        public var kind: SyncKind
        /// The chat id, `task:ID` or `env:NAME`: what `claude sync decide` takes.
        public var key: String
        public var title: String?
        public var status: Status
        /// For `waits`: why.
        public var waits: [SyncPending.Waiting.Reason]
        /// A chat: when its entry changed last. Never set for a task or an environment.
        public var changedAt: Date?
        /// One per member, in the order of the profile's accounts.
        public var accounts: [Holding]
        /// A chat: the folder it runs in.
        public var folder: String?
        /// A task: when it runs.
        public var schedule: Schedule?
        /// A task: whether the copy shown is switched on.
        public var enabled: Bool?
        /// A task: the newest last run of the accounts.
        public var lastRun: Date?
        /// A task that is the Claude app's own import of another task: that task's key.
        public var importedFrom: String?
        /// An environment as the accounts are to hold it.
        public var environment: EnvironmentSummary?
        /// An environment one account renamed, which the next sync renames in the others too:
        /// the key it had.
        public var renamedFrom: String?

        /// The name an environment had before one account renamed it, as its old key holds it:
        /// trimmed and in lower case. `nil` when it was not renamed.
        public var previousName: String? {
            guard let renamedFrom, !renamedFrom.isEmpty else { return nil }
            let name = renamedFrom.hasPrefix("env:") ? String(renamedFrom.dropFirst(4)) : renamedFrom
            return name.isEmpty ? nil : name
        }

        /// What shows in the first column: the title, else the start of the key.
        public var name: String {
            if let title, !title.isEmpty { return title }
            let id = key.split(separator: ":", maxSplits: 1).last.map(String.init) ?? key
            return String(id.prefix(8))
        }

        /// How `account` holds it; `nil` when the account is not a member of its profile.
        public func holding(_ account: String) -> Holding? {
            accounts.first { $0.account == account }
        }

        /// The accounts of its profile for the Accounts column and the strip under the table, in
        /// the profile's order. An account that runs the Claude app's own import of a task does
        /// not hold the task itself.
        public func entries(members: [String], name: (String) -> String) -> [AccountEntry] {
            members.map { member in
                let mark: AccountMark? = switch holding(member)?.state {
                case .listed: .has
                case .missing: .missing
                case .differs: .differs
                case .unreadable: .unknown
                case .other(let raw): .other(raw)
                case .imported, nil: nil
                }
                return AccountEntry(name(member), mark)
            }
        }

        /// The accounts that keep this task switched off because it runs in the cloud there.
        public var keptOffInCloud: [String] {
            accounts.filter { $0.cloudLinked && $0.enabled != true }.map(\.account)
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            kind = try container.decode(SyncKind.self, forKey: .kind)
            key = try container.decode(String.self, forKey: .key)
            title = try container.decodeIfPresent(String.self, forKey: .title)
            status = try container.decode(Status.self, forKey: .status)
            waits = try container.decodeIfPresent([SyncPending.Waiting.Reason].self, forKey: .waits) ?? []
            changedAt = try container.decodeIfPresent(Date.self, forKey: .changedAt)
            accounts = try container.decodeIfPresent([Holding].self, forKey: .accounts) ?? []
            folder = try container.decodeIfPresent(String.self, forKey: .folder)
            schedule = try container.decodeIfPresent(Schedule.self, forKey: .schedule)
            enabled = try container.decodeIfPresent(Bool.self, forKey: .enabled)
            lastRun = try container.decodeIfPresent(Date.self, forKey: .lastRun)
            importedFrom = try container.decodeIfPresent(String.self, forKey: .importedFrom)
            environment = try container.decodeIfPresent(EnvironmentSummary.self, forKey: .environment)
            renamedFrom = try container.decodeIfPresent(String.self, forKey: .renamedFrom)
        }
    }

    public struct Profile: Codable, Sendable, Hashable, Identifiable {
        public var name: String
        /// Why this profile could not be read; the three lists are then empty.
        public var error: String?
        /// The `account/organization` of every member, in the profile's order.
        public var accounts: [String]
        public var chats: [Item]
        public var tasks: [Item]
        public var environments: [Item]
        /// Why the Claude app's store of environments cannot be read right now. `environments`
        /// is then empty; the chats and scheduled tasks still show.
        public var environmentsError: String?

        public var id: String { name }

        /// Why the items of `part` could not be read: the whole profile, or for environments
        /// the Claude app's store of them. `nil` when they could.
        public func readError(_ part: Part) -> String? {
            if let error { return error }
            return part == .environments ? environmentsError : nil
        }

        public func items(_ part: Part) -> [Item] {
            switch part {
            case .chats: chats
            case .tasks: tasks
            case .environments: environments
            }
        }

        public init(from decoder: any Decoder) throws {
            let container = try decoder.container(keyedBy: CodingKeys.self)
            name = try container.decode(String.self, forKey: .name)
            error = try container.decodeIfPresent(String.self, forKey: .error)
            accounts = try container.decodeIfPresent([String].self, forKey: .accounts) ?? []
            chats = try container.decodeIfPresent([Item].self, forKey: .chats) ?? []
            tasks = try container.decodeIfPresent([Item].self, forKey: .tasks) ?? []
            environments = try container.decodeIfPresent([Item].self, forKey: .environments) ?? []
            environmentsError = try container.decodeIfPresent(String.self, forKey: .environmentsError)
        }
    }

    public var profiles: [Profile]

    /// The items of one part that wait for the user's decision, over every profile: the
    /// orange count in the sidebar.
    public func decisions(_ part: Part) -> Int {
        profiles.reduce(0) { $0 + $1.items(part).count { $0.status == .toDecide } }
    }

    /// The profiles that could not be read.
    public var unreadProfiles: [Profile] {
        profiles.filter { $0.error != nil }
    }
}

/// The filter at the top of the Chats, Scheduled Tasks and Environments screens.
public enum SyncItemFilter: String, Sendable, Hashable, CaseIterable, Identifiable {
    case all
    case toDecide
    case waiting

    public var id: Self { self }

    public var title: String {
        switch self {
        case .all: "All"
        case .toDecide: "To decide"
        case .waiting: "Waiting"
        }
    }

    public func matches(_ item: SyncItems.Item) -> Bool {
        switch self {
        case .all: true
        case .toDecide: item.status == .toDecide
        case .waiting: item.status == .waits
        }
    }

    /// The rows of one part that show, what needs the user first; equal ranks keep the tool's
    /// order.
    public func rows(_ items: [SyncItems.Item]) -> [SyncItems.Item] {
        items.enumerated()
            .filter { matches($0.element) }
            .sorted { ($0.element.status.rank, $0.offset) < ($1.element.status.rank, $1.offset) }
            .map(\.element)
    }

    /// The title of the screen when the filter leaves nothing.
    public func emptyTitle(_ part: SyncItems.Part) -> String {
        switch self {
        case .all:
            switch part {
            case .chats: "No chats"
            case .tasks: "No scheduled tasks"
            case .environments: "No environments"
            }
        case .toDecide: "Nothing to decide"
        case .waiting: "Nothing waits"
        }
    }

    /// What that empty screen says.
    public func emptyText(_ part: SyncItems.Part) -> String {
        switch (self, part) {
        case (.all, .chats): "The accounts of your profiles have no chats in the Code tab yet."
        case (.all, .tasks): "Make one in the Claude app and it shows up here for every account of the profile."
        case (.all, .environments): "Save one in the Code tab of the Claude app and it shows up here."
        case (.toDecide, .chats): "No chat waits for your decision."
        case (.toDecide, .tasks): "No scheduled task waits for your decision."
        case (.toDecide, .environments): "No environment waits for your decision."
        case (.waiting, .chats): "Every chat is written where it belongs."
        case (.waiting, .tasks): "Every scheduled task is written where it belongs."
        case (.waiting, .environments): "Every environment is written where it belongs."
        }
    }
}

/// What waits for the Claude app on one screen, as a banner: a title and a sentence.
public struct SyncWaitNotice: Sendable, Hashable {
    public var title: String
    /// The sentence under the title; empty when the title says it all.
    public var text: String

    /// The tooltip of the status of an item that waits for this reason.
    public var statusText: String {
        text.isEmpty ? "Waits for the Claude app." : text
    }

    /// The banner for `count` items of `part` that wait for `reason`. `accounts` names the
    /// accounts whose lists the changes are for, as `claude sync pending` gives them: the
    /// account the app has open, or the one it left and may still hold a chat of. Empty when
    /// that is not known.
    public static func make(_ reason: SyncPending.Waiting.Reason, part: SyncItems.Part, count: Int, accounts: String?) -> SyncWaitNotice {
        let one = count == 1
        let items = part.counted(count)
        let them = one ? "it" : "them"
        let they = one ? "It" : "They"
        switch reason {
        case .appOpen:
            let open = accounts.map { "The Claude app has \($0) open" } ?? "The Claude app has their account open"
            switch part {
            case .chats:
                return SyncWaitNotice(
                    title: "\(items) \(one ? "waits" : "wait") for the Claude app",
                    text: "\(open). Its chats are written when you switch to another organization or quit the app."
                )
            case .tasks:
                return SyncWaitNotice(
                    title: "\(items) \(one ? "waits" : "wait") for the Claude app",
                    text: "\(open) and would write its own list back. \(one ? "The task is" : "The tasks are") written when you switch to another organization or quit the app."
                )
            case .environments:
                return environments(count)
            }
        case .chatHeld:
            let back = accounts.map { "has gone back to \($0) and away again" } ?? "has gone back to the organization it left and away again"
            return SyncWaitNotice(
                title: "\(items) \(one ? "waits" : "wait"): the Claude app still holds \(them)",
                text: "\(they) \(one ? "was" : "were") at work when you switched organization. \(they) \(one ? "is" : "are") written once the app is quit, or \(back)."
            )
        case .logIncomplete:
            return SyncWaitNotice(
                title: "\(items) \(one ? "waits" : "wait") until the Claude app is quit once",
                text: "Chatkeep cannot tell which organization the app has open. Quit the Claude app once and \(one ? "it is" : "they are") written."
            )
        case .environments:
            return environments(count)
        case .unknown:
            // A reason from a newer tool waits for the Claude app, as the JSON contract says;
            // the tool's own word is not shown.
            return SyncWaitNotice(title: "\(items) \(one ? "waits" : "wait") for the Claude app", text: "")
        }
    }

    private static func environments(_ count: Int) -> SyncWaitNotice {
        SyncWaitNotice(
            title: count == 1
                ? "1 environment change waits until the Claude app is quit"
                : "\(count) environment changes wait until the Claude app is quit",
            text: "Environments change only while the Claude app is quit. Chatkeep makes a backup first."
        )
    }

    /// One banner per reason the items of `part` wait for, the known reasons first, each with
    /// how many items wait for it. An item that waits for two reasons counts under both.
    public static func all(
        _ items: [SyncItems.Item],
        part: SyncItems.Part,
        accounts: (SyncPending.Waiting.Reason) -> String?
    ) -> [SyncWaitNotice] {
        let waiting = items.filter { $0.status == .waits }
        var reasons: [SyncPending.Waiting.Reason] = SyncPending.Waiting.Reason.known
        for item in waiting {
            for reason in item.waits where !reasons.contains(reason) {
                reasons.append(reason)
            }
        }
        var notices: [SyncWaitNotice] = []
        for reason in reasons {
            let count = waiting.count { $0.waits.contains(reason) }
            guard count > 0 else { continue }
            let notice = make(reason, part: part, count: count, accounts: accounts(reason))
            if !notices.contains(notice) { notices.append(notice) }
        }
        // An item that waits without a reason still says that it waits.
        let unexplained = waiting.count { $0.waits.isEmpty }
        if unexplained > 0 {
            let one = unexplained == 1
            notices.append(SyncWaitNotice(
                title: "\(part.counted(unexplained)) \(one ? "waits" : "wait") for the Claude app",
                text: "\(one ? "It is" : "They are") written once the Claude app lets go of \(one ? "it" : "them")."
            ))
        }
        return notices
    }
}

extension SyncItems.Schedule {
    /// When the task runs, in words: `Every day at 12:00`, `Weekdays at 08:30`, `Mondays at
    /// 09:00`, `Day 1 of the month at 10:00`, `Once, on 3 Dec 2026 at 14:00`. A cron line these
    /// words do not cover is a `Custom schedule`; `customTiming` gives it as written.
    public func words(timeZone: TimeZone = .current, locale: Locale = .current) -> String? {
        if let fireAt {
            var style = Date.FormatStyle(date: .abbreviated, time: .shortened, locale: locale)
            style.timeZone = timeZone
            return "Once, on \(fireAt.formatted(style))"
        }
        guard let cron = cron?.trimmingCharacters(in: .whitespaces), !cron.isEmpty else { return nil }
        return Self.cronWords(cron) ?? Self.custom
    }

    /// The timing as written, for the tooltip, when the words cannot say it; `nil` when they can.
    public func customTiming(timeZone: TimeZone = .current, locale: Locale = .current) -> String? {
        guard words(timeZone: timeZone, locale: locale) == Self.custom else { return nil }
        return cron?.trimmingCharacters(in: .whitespaces)
    }

    public static let custom = "Custom schedule"

    /// The words for a cron line; `nil` for one they do not cover.
    private static func cronWords(_ cron: String) -> String? {
        let fields = cron.split(separator: " ", omittingEmptySubsequences: true).map(String.init)
        guard fields.count == 5,
              let minute = Int(fields[0]), (0..<60).contains(minute),
              let hour = Int(fields[1]), (0..<24).contains(hour),
              fields[3] == "*"
        else { return nil }
        let time = String(format: "%02d:%02d", hour, minute)
        let (day, weekday) = (fields[2], fields[4])
        if day == "*" {
            switch weekday {
            case "*": return "Every day at \(time)"
            case "1-5", "MON-FRI", "mon-fri": return "Weekdays at \(time)"
            case "0,6", "6,0", "SAT,SUN", "sat,sun": return "Weekends at \(time)"
            default:
                guard let number = Int(weekday), (0...7).contains(number) else { return nil }
                let names = ["Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays", "Sundays"]
                return "\(names[number]) at \(time)"
            }
        }
        guard weekday == "*", let number = Int(day), (1...31).contains(number) else { return nil }
        return "Day \(number) of the month at \(time)"
    }
}
