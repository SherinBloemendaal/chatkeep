import Foundation

/// `claude accounts ls`: one row per organization of each Claude desktop app account.
public struct AccountList: Codable, Sendable, Hashable, ResultPayload {
    /// What the Claude app has open, by the same look a sync takes.
    public struct App: Codable, Sendable, Hashable {
        /// The Claude app runs; `nil` when the running programs could not be read, so it is not
        /// known.
        public var running: Bool?
        /// The `account/organization` it has open, when that is beyond doubt.
        public var open: String?
        /// Whether `open` can be believed: true while the app is quit and when `open` is set.
        public var openKnown: Bool
        /// Why `running` is not known; `nil` otherwise and from an older tool.
        public var error: String?

        public init(running: Bool?, open: String? = nil, openKnown: Bool, error: String? = nil) {
            self.running = running
            self.open = open
            self.openKnown = openKnown
            self.error = error
        }
    }

    /// Missing from a tool from before it said what the app has open.
    public var app: App?
    public var accounts: [Account]
}

public struct Account: Codable, Sendable, Hashable, Identifiable {
    /// The account id.
    public var account: String
    /// Its name, else its e-mail address, else the start of its id.
    public var label: String
    /// The name given with `claude accounts name`.
    public var name: String?
    public var email: String?
    /// The name of the person, when the tool knows it; `nil` from an older tool too.
    public var fullName: String? = nil
    /// The organization id.
    public var organization: String
    /// The name of the organization, when the tool knows it; `nil` from an older tool too.
    public var organizationName: String? = nil
    /// `account/organization`: the value sync profiles store and accept.
    public var member: String
    /// Chats the app lists for it.
    public var chats: Int
    /// Of those, chats whose transcript is on this machine.
    public var onDisk: Int
    public var signedIn: Bool
    /// The folder the app keeps the list in.
    public var dir: String

    public var id: String { member }
}

/// `claude accounts doctor`.
public struct AccountsDoctor: Codable, Sendable, Hashable, ResultPayload {
    /// The account the desktop app is signed in with.
    public struct Desktop: Codable, Sendable, Hashable {
        public var account: String
        public var label: String
        public var name: String?
        public var email: String?
        public var fullName: String? = nil
        public var organizations: [String]
        /// The name of each of `organizations`, where the tool knows it; missing from an older
        /// tool.
        public var organizationNames: [String?]? = nil
    }

    /// An account seen in a Claude Code session or a login.
    public struct Seen: Codable, Sendable, Hashable {
        public var account: String
        public var label: String
        public var email: String?
        public var fullName: String? = nil
        public var organization: String?
        public var organizationName: String?
    }

    /// An account as the Claude app's own data describes it.
    public struct Stored: Codable, Sendable, Hashable {
        public struct Organization: Codable, Sendable, Hashable {
            public var id: String
            public var name: String?
        }

        public var account: String
        public var label: String
        public var email: String?
        public var fullName: String?
        /// The organizations the account is a member of.
        public var organizations: [Organization]
    }

    public struct Finding: Codable, Sendable, Hashable {
        public enum Level: TolerantValue {
            case ok
            case warn
            case info
            case hint
            /// A word this app does not know yet, as the tool wrote it.
            case unknown(String)

            public static let known: [Self] = [.ok, .warn, .info, .hint]

            public var rawValue: String {
                switch self {
                case .ok: "ok"
                case .warn: "warn"
                case .info: "info"
                case .hint: "hint"
                case .unknown(let raw): raw
                }
            }
        }

        public var level: Level
        public var text: String
    }

    /// The desktop app keeps data on this machine.
    public var desktopApp: Bool
    public var desktop: Desktop?
    /// The account of the Claude Code session chatkeep runs in.
    public var session: Seen?
    /// The last login in `.claude.json`.
    public var login: Seen?
    /// The accounts the Claude app's own data describes; missing from an older tool.
    public var appStorage: [Stored]? = nil
    /// The `claude` command on PATH.
    public var claudeCommand: String?
    /// Entries `claude accounts prune` would remove.
    public var staleCaches: Int
    public var findings: [Finding]
}

/// `claude sync profiles`.
public struct SyncProfiles: Codable, Sendable, Hashable, ResultPayload {
    public struct Profile: Codable, Sendable, Hashable, Identifiable {
        public var name: String
        public var accounts: [Member]

        public var id: String { name }

        /// Why an account cannot be taken out, for the tooltip of its remove button; `nil` when
        /// it can. A profile syncs between at least two accounts.
        public var removeMemberProblem: String? {
            accounts.count > 2 ? nil : "A sync profile needs at least two accounts. Remove the profile instead."
        }
    }

    public struct Member: Codable, Sendable, Hashable, Identifiable {
        public var account: String
        public var label: String
        public var name: String?
        public var email: String?
        public var fullName: String? = nil
        public var organization: String?
        public var organizationName: String? = nil
        /// The stored `account/organization`.
        public var member: String
        public var signedIn: Bool

        public var id: String { member }
    }

    /// Sorted by name.
    public var profiles: [Profile]
    public var auto: AutoSyncStatus

    /// The names of the profiles an `account/organization` syncs in, in the order they are listed.
    public func names(containing member: String) -> [String] {
        profiles.filter { $0.accounts.contains { $0.member == member } }.map(\.name)
    }
}

/// What a sync carries between accounts: a chat, or an item of the desktop app that syncs the
/// same way.
public enum SyncKind: TolerantValue {
    case chat
    /// A scheduled task of the desktop app.
    case task
    /// A saved environment of the desktop app: the folders, model and effort to start work with.
    case environment
    /// A word this app does not know yet, as the tool wrote it.
    case unknown(String)

    public static let known: [Self] = [.chat, .task, .environment]

    public var rawValue: String {
        switch self {
        case .chat: "chat"
        case .task: "task"
        case .environment: "environment"
        case .unknown(let raw): raw
        }
    }

    /// `1 chat`, `2 scheduled tasks`, `3 environments`. A kind this app does not know is an
    /// other item, as its plural is not known either.
    public func counted(_ count: Int) -> String {
        switch self {
        case .chat: count == 1 ? "1 chat" : "\(count) chats"
        case .task: count == 1 ? "1 scheduled task" : "\(count) scheduled tasks"
        case .environment: count == 1 ? "1 environment" : "\(count) environments"
        case .unknown: count == 1 ? "1 other item" : "\(count) other items"
        }
    }
}

/// `claude sync pending`: what waits in each sync profile. For a decision: a chat, scheduled task
/// or environment that one account deleted while another account of the profile still lists it,
/// and an environment that each account changed in its own way. For the desktop app: changes
/// that are ready, counted per account.
public struct SyncPending: Codable, Sendable, Hashable, ResultPayload {
    public struct Chat: Codable, Sendable, Hashable, Identifiable {
        /// What it is. Missing from older tools, which only synced chats.
        public var kind: SyncKind?
        /// The chat id, `task:ID` for a scheduled task, or `env:NAME` for an environment.
        public var chat: String
        public var title: String?
        /// The `account/organization` of every account that deleted it.
        public var deletedIn: [String]
        /// The `account/organization` of every account that still lists it.
        public var listedIn: [String]
        /// Removing it has to wait: the desktop app is open with an account that lists it. For an
        /// environment this holds while the app is open at all, and putting it back waits too.
        public var removeWaits: Bool
        /// For an environment: the version that is still listed. Missing for chats and tasks.
        public var environment: EnvironmentSummary?

        public var id: String { chat }
        public var isTask: Bool { kind == .task }
        public var isEnvironment: Bool { kind == .environment }

        /// Whether a decision cannot be carried out now. Keeping never waits: it only changes
        /// what chatkeep records. Putting back waits for an environment alone, as the open
        /// desktop app would write its own list of environments back over it.
        public func waits(for decision: SyncDecision) -> Bool {
            guard removeWaits else { return false }
            switch decision {
            case .remove: return true
            case .keep: return false
            case .restore: return isEnvironment
            }
        }
    }

    /// An environment whose versions differ between the accounts of a profile, so no version can
    /// win by itself: the user picks one, or keeps them apart.
    public struct Conflict: Codable, Sendable, Hashable, Identifiable {
        /// One version, and every account that has it.
        public struct Version: Codable, Sendable, Hashable {
            /// The `account/organization` of each account with this version. Any of them names the
            /// version in `claude sync decide --use`.
            public var accounts: [String]
            public var environment: EnvironmentSummary
        }

        /// `env:NAME`, as `claude sync decide` takes it.
        public var key: String
        public var kind: SyncKind
        /// The environment's name.
        public var title: String
        /// The accounts held one version at an earlier sync and changed it differently since.
        /// `false` when chatkeep never saw them agree.
        public var agreedBefore: Bool
        /// The desktop app is open, so a choice cannot be carried out now.
        public var waits: Bool
        /// The settings that are not the same in every version.
        public var differs: [EnvironmentSummary.Field]
        /// The most recently used first.
        public var versions: [Version]
        /// The names of other environments whose model or effort changes when a version is
        /// picked: the desktop app keeps one model and effort per folder. Missing from older
        /// tools.
        public var alsoChanges: [String]
        /// How the conflict is now, for `claude sync decide --expect KEY=FINGERPRINT`: the tool
        /// refuses with `conflict_changed` when it no longer matches. Missing from older tools.
        public var fingerprint: String? = nil

        public var id: String { key }

        /// Every account that lists it agrees, so there is nothing to compare: it waits because
        /// it cannot be copied to the other accounts as it is.
        public var hasOneVersion: Bool { versions.count == 1 }

        /// The title of the sheet that shows its versions.
        public var compareTitle: String {
            hasOneVersion
                ? "\u{201C}\(title)\u{201D} shares a folder with another environment"
                : "\u{201C}\(title)\u{201D} differs between accounts"
        }

        /// What that sheet is for, under its title.
        public var compareIntro: String {
            hasOneVersion
                ? "Model and effort belong to the folder in the Claude app. Copying this environment to the other accounts changes the other environment in that folder there."
                : "An environment is a saved way to start work in the Claude app: folders, model and effort. Pick the one every account should have."
        }

        /// Why chatkeep cannot settle it by itself, as a sentence.
        public var whyItWaits: String {
            if hasOneVersion {
                return "This environment cannot go to the other accounts without changing another environment in the same folder there."
            }
            guard agreedBefore else {
                return "chatkeep has not synced it before, so it cannot tell which one you changed."
            }
            let accounts = versions.reduce(0) { $0 + $1.accounts.count }
            return accounts == 2
                ? "Both accounts changed it since the last sync."
                : "The accounts changed it in different ways since the last sync."
        }

        /// What differs, in words: `folders and model`. The folder work starts in and the other
        /// folders are both folders here, so the phrase never says folder twice.
        public var differences: String {
            var words: [String] = []
            for field in differs where !words.contains(field.words) {
                words.append(field.words)
            }
            return Words.list(words)
        }
    }

    /// Changes that are ready and wait for the desktop app. Nobody has to decide on them.
    public struct Waiting: Codable, Sendable, Hashable {
        /// Why changes wait.
        public enum Reason: TolerantValue {
            /// The desktop app has that account or organization open and would write its own
            /// copy back.
            case appOpen
            /// The desktop app may still hold the chat from an organization it has left, and
            /// would write its own copy back.
            case chatHeld
            /// The desktop app's log does not go back to when the app started, so which chats
            /// it still holds from lists it left cannot be told.
            case logIncomplete
            /// Environments are only written while the desktop app is quit.
            case environments
            /// A word this app does not know yet, as the tool wrote it.
            case unknown(String)

            public static let known: [Self] = [.appOpen, .chatHeld, .logIncomplete, .environments]

            public var rawValue: String {
                switch self {
                case .appOpen: "app_open"
                case .chatHeld: "chat_held"
                case .logIncomplete: "log_incomplete"
                case .environments: "environments"
                case .unknown(let raw): raw
                }
            }

            /// What `count` changes wait for, as a sentence without its end.
            public func sentence(_ count: Int) -> String {
                let changes = count == 1 ? "1 change waits" : "\(count) changes wait"
                switch self {
                case .appOpen:
                    return "\(changes) until the Claude app is quit or switched to another organization"
                case .chatHeld:
                    let chats = count == 1 ? "that chat" : "those chats"
                    return "\(changes) until the Claude app is quit, or has gone back to the organization it left and away again: it still holds \(chats) from there"
                case .logIncomplete:
                    return "\(changes): the log of the Claude app does not go back to when the app started, so chatkeep cannot tell which chats the app still holds; quit the Claude app once"
                case .environments:
                    let changes = count == 1 ? "1 environment change waits" : "\(count) environment changes wait"
                    return "\(changes) until the Claude app is quit"
                case .unknown:
                    return "\(changes) for the Claude app"
                }
            }
        }

        /// The `account/organization` whose lists the changes are for.
        public var account: String
        public var changes: Int
        public var reason: Reason
    }

    public struct Profile: Codable, Sendable, Hashable, Identifiable {
        public var name: String
        /// Why this profile could not be read; `chats` and `conflicts` are then empty.
        public var error: String?
        /// What one account deleted while another still lists it.
        public var chats: [Chat]
        /// Environments that differ between the accounts. Missing from older tools.
        public var conflicts: [Conflict]
        /// Changes that wait for the desktop app. Missing from older tools.
        public var waiting: [Waiting] = []

        public var id: String { name }
        /// Every decision that waits here: the deleted items and the environments that differ.
        public var count: Int { chats.count + conflicts.count }
    }

    public var profiles: [Profile]

    /// How many decisions wait, over every profile.
    public var count: Int { profiles.reduce(0) { $0 + $1.count } }

    /// What waits for the desktop app, one sentence per reason, each with the changes of every
    /// account added up: `12 changes wait until the Claude app is quit or switched to another
    /// organization`. Reasons a newer tool gives are counted together.
    public static func waitingSentences(_ waiting: [Waiting]) -> [String] {
        var sentences = Waiting.Reason.known.compactMap { reason -> String? in
            let count = waiting.filter { $0.reason == reason }.reduce(0) { $0 + $1.changes }
            return count > 0 ? reason.sentence(count) : nil
        }
        let others = waiting.filter { !$0.reason.isKnown }
        if let other = others.first {
            sentences.append(other.reason.sentence(others.reduce(0) { $0 + $1.changes }))
        }
        return sentences
    }

    /// What waits, in words, each kind with its own count: `1 chat`, `2 chats and 1 scheduled
    /// task`, `2 chats, 1 scheduled task and 1 environment`. An environment that differs between
    /// accounts counts as an environment.
    public static func counted(_ waiting: [Chat], conflicts: [Conflict] = []) -> String {
        let kinds = waiting.map { $0.kind ?? .chat } + conflicts.map(\.kind)
        var parts = SyncKind.known.compactMap { kind in
            let count = kinds.count { $0 == kind }
            return count > 0 ? kind.counted(count) : nil
        }
        // Kinds from a newer tool are counted together: each of them is an other item.
        if let other = kinds.first(where: { !$0.isKnown }) {
            parts.append(other.counted(kinds.count { !$0.isKnown }))
        }
        return parts.isEmpty ? "nothing" : Words.list(parts)
    }

    /// What the sheet that decides on them is about: chats, scheduled tasks, or both. With an
    /// environment among them, deleted or differing between accounts, they are items: three
    /// kinds do not fit a title.
    public static func deletedTitle(_ waiting: [Chat], conflicts: [Conflict] = []) -> String {
        if !conflicts.isEmpty || waiting.contains(where: { $0.isEnvironment || $0.kind?.isKnown == false }) {
            return "Deleted Items"
        }
        let tasks = waiting.contains(where: \.isTask)
        let chats = waiting.contains { !$0.isTask }
        switch (chats, tasks) {
        case (true, true): return "Deleted Chats and Tasks"
        case (false, true): return "Deleted Scheduled Tasks"
        default: return "Deleted Chats"
        }
    }
}

extension SyncPending.Conflict {
    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        key = try container.decode(String.self, forKey: .key)
        kind = try container.decode(SyncKind.self, forKey: .kind)
        title = try container.decode(String.self, forKey: .title)
        agreedBefore = try container.decode(Bool.self, forKey: .agreedBefore)
        waits = try container.decode(Bool.self, forKey: .waits)
        differs = try container.decode([EnvironmentSummary.Field].self, forKey: .differs)
        versions = try container.decode([Version].self, forKey: .versions)
        // A tool from before it told which other environments a pick changes writes none.
        alsoChanges = try container.decodeIfPresent([String].self, forKey: .alsoChanges) ?? []
        fingerprint = try container.decodeIfPresent(String.self, forKey: .fingerprint)
    }
}

extension SyncPending.Profile {
    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        name = try container.decode(String.self, forKey: .name)
        error = try container.decodeIfPresent(String.self, forKey: .error)
        chats = try container.decode([SyncPending.Chat].self, forKey: .chats)
        // A tool from before environments synced writes no conflicts at all.
        conflicts = try container.decodeIfPresent([SyncPending.Conflict].self, forKey: .conflicts) ?? []
        // A tool from before it told what waits for the desktop app writes none.
        waiting = try container.decodeIfPresent([SyncPending.Waiting].self, forKey: .waiting) ?? []
    }
}

/// A saved environment of the desktop app, as far as chatkeep shows it: enough to tell its
/// versions apart.
public struct EnvironmentSummary: Codable, Sendable, Hashable {
    /// How work starts in one folder.
    public struct FolderSetting: Codable, Sendable, Hashable {
        /// Whether work starts in a git worktree; `nil` leaves it to the app.
        public var worktree: Bool?
        /// The branch a worktree starts from.
        public var branch: String?
    }

    /// A setting, as `differs` names it.
    public enum Field: TolerantValue {
        case name
        case target
        case cwd
        case folders
        case folderSettings
        case model
        case effort
        case worktree
        case fastMode
        /// A setting the summary does not show.
        case other
        /// A word this app does not know yet, as the tool wrote it.
        case unknown(String)

        public static let known: [Self] = [.name, .target, .cwd, .folders, .folderSettings, .model, .effort, .worktree, .fastMode, .other]

        public var rawValue: String {
            switch self {
            case .name: "name"
            case .target: "target"
            case .cwd: "cwd"
            case .folders: "folders"
            case .folderSettings: "folder_settings"
            case .model: "model"
            case .effort: "effort"
            case .worktree: "worktree"
            case .fastMode: "fast_mode"
            case .other: "other"
            case .unknown(let raw): raw
            }
        }

        /// The setting in plain words, for `Differs in …`.
        public var words: String {
            switch self {
            case .name: "name"
            case .target: "where it runs"
            case .cwd, .folders: "folders"
            case .folderSettings: "folder settings"
            case .model: "model"
            case .effort: "effort"
            case .worktree: "worktree"
            case .fastMode: "fast mode"
            case .other: "other settings"
            case .unknown(let raw): raw.replacingOccurrences(of: "_", with: " ")
            }
        }
    }

    public var name: String
    /// Where work runs, as the app names it.
    public var target: String?
    /// The folder work starts in.
    public var cwd: String?
    /// The other folders it opens.
    public var folders: [String]
    /// Per folder path.
    public var folderSettings: [String: FolderSetting]
    /// The model id, such as `claude-opus-5-5`.
    public var model: String?
    public var effort: String?
    /// Whether work starts in a git worktree; `nil` leaves it to the app.
    public var worktree: Bool?
    public var fastMode: Bool?
    public var lastUsed: Date?

    /// The folder work starts in and the other folders, each counted once.
    public var folderCount: Int {
        Set((cwd.map { [$0] } ?? []) + folders).count
    }

    /// A few words to recognize it in a list: `Opus 5.5, high effort, 2 folders`. Empty when the
    /// summary holds none of these.
    public var brief: String {
        var parts: [String] = []
        if let model { parts.append(Self.modelName(model)) }
        if let effort { parts.append("\(effort.lowercased()) effort") }
        if folderCount > 0 { parts.append(folderCount == 1 ? "1 folder" : "\(folderCount) folders") }
        return parts.joined(separator: ", ")
    }

    /// A model id as people say it: `claude-opus-5-5` is `Opus 5.5`, `claude-fable-5` is
    /// `Fable 5`. Any other form, such as an id with a date at the end, shows as the tool wrote
    /// it, so two ids that differ never look the same.
    public static func modelName(_ id: String) -> String {
        let parts = id.split(separator: "-", omittingEmptySubsequences: false)
        guard parts.count == 3 || parts.count == 4, parts[0] == "claude" else { return id }
        let family = parts[1]
        let version = parts[2...]
        let isFamily = !family.isEmpty && family.allSatisfy { letter in ("a"..."z").contains(letter) }
        // A part of more than two digits is a date, and such an id shows as written.
        let isVersion = version.allSatisfy { number in
            (1...2).contains(number.count) && number.allSatisfy { digit in ("0"..."9").contains(digit) }
        }
        guard isFamily, isVersion else { return id }
        return "\(family.prefix(1).uppercased())\(family.dropFirst()) \(version.joined(separator: "."))"
    }

    /// An effort as a value on its own: `high` is `High`.
    public static func effortName(_ effort: String) -> String {
        "\(effort.prefix(1).uppercased())\(effort.dropFirst())"
    }
}

/// `claude sync auto status`: whether the background sync runs.
public struct AutoSyncStatus: Codable, Sendable, Hashable, ResultPayload {
    public enum State: TolerantValue {
        /// Installed and running.
        case on
        /// Installed but not running.
        case stopped
        case off
        /// A word this app does not know yet, as the tool wrote it.
        case unknown(String)

        public static let known: [Self] = [.on, .stopped, .off]

        public var rawValue: String {
            switch self {
            case .on: "on"
            case .stopped: "stopped"
            case .off: "off"
            case .unknown(let raw): raw
            }
        }
    }

    public var state: State
    public var installed: Bool
    public var running: Bool
    public var logPath: String
}

/// `claude sync log`: the newest changes, oldest first.
public struct SyncLog: Codable, Sendable, Hashable, ResultPayload {
    public struct Entry: Codable, Sendable, Hashable {
        public enum Action: TolerantValue {
            case add
            case update
            case remove
            /// A deleted item the user chose to keep where it is still listed, or an environment
            /// whose versions the user kept apart.
            case keep
            /// A message from the watcher; `title` holds its text.
            case note
            /// A connector or plugin was added to Claude Code on this Mac.
            case makeLocal
            /// A connector or plugin was taken out of Claude Code on this Mac.
            case removeLocal
            /// A word this app does not know yet, as the tool wrote it.
            case unknown(String)

            public static let known: [Self] = [.add, .update, .remove, .keep, .note, .makeLocal, .removeLocal]

            public var rawValue: String {
                switch self {
                case .add: "add"
                case .update: "update"
                case .remove: "remove"
                case .keep: "keep"
                case .note: "note"
                case .makeLocal: "make_local"
                case .removeLocal: "remove_local"
                case .unknown(let raw): raw
                }
            }
        }

        public enum Source: TolerantValue {
            /// A sync someone ran.
            case manual
            /// The background sync.
            case watch
            /// A word this app does not know yet, as the tool wrote it.
            case unknown(String)

            public static let known: [Self] = [.manual, .watch]

            public var rawValue: String {
                switch self {
                case .manual: "manual"
                case .watch: "watch"
                case .unknown(let raw): raw
                }
            }
        }

        /// When (the last time, for a repeated change).
        public var at: Date?
        public var profile: String?
        public var action: Action
        public var chat: String?
        /// What changed. Missing from older tools, and from a note that is about no one kind.
        public var kind: SyncKind?
        /// The chat title, the name of a task or environment, or the text of a note.
        public var title: String?
        /// The `account/organization` whose list changed.
        public var account: String?
        /// Who started it. Missing from a row that does not say.
        public var source: Source?
        /// For an update: what differed. A renamed environment has `name` here.
        public var changed: [String]
        /// How often this happened in a row.
        public var times: Int

        /// The kind to show: an older tool that wrote none only synced chats, while a note shows
        /// a kind only when it names one.
        public var shownKind: SyncKind? {
            kind ?? (action == .note ? nil : .chat)
        }
    }

    public var entries: [Entry]

    public init(entries: [Entry]) {
        self.entries = entries
    }

    /// Rows are read one by one: a row this app cannot read, such as one from a newer tool that
    /// leaves out a field, is skipped instead of hiding the whole list.
    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        var rows = try container.nestedUnkeyedContainer(forKey: .entries)
        var entries: [Entry] = []
        while !rows.isAtEnd {
            if let entry = try? rows.decode(Entry.self) {
                entries.append(entry)
            } else {
                // Step over the row that could not be read.
                _ = try rows.decode(Skipped.self)
            }
        }
        self.entries = entries
    }

    /// Takes any value, so a row that cannot be read is stepped over whatever it holds.
    private struct Skipped: Decodable {
        init(from decoder: any Decoder) throws {}
    }
}

extension SyncLog.Entry {
    /// Only the action is needed. The rest is filled in when the row leaves it out, as rows about
    /// connectors and plugins name no profile or account.
    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        at = try container.decodeIfPresent(Date.self, forKey: .at)
        profile = try container.decodeIfPresent(String.self, forKey: .profile)
        action = try container.decode(Action.self, forKey: .action)
        chat = try container.decodeIfPresent(String.self, forKey: .chat)
        kind = try container.decodeIfPresent(SyncKind.self, forKey: .kind)
        title = try container.decodeIfPresent(String.self, forKey: .title)
        account = try container.decodeIfPresent(String.self, forKey: .account)
        source = try container.decodeIfPresent(Source.self, forKey: .source)
        changed = try container.decodeIfPresent([String].self, forKey: .changed) ?? []
        times = try container.decodeIfPresent(Int.self, forKey: .times) ?? 1
    }
}

/// Words in a sentence.
enum Words {
    /// `a`, `a and b`, `a, b and c`: the app writes no comma before the last one.
    static func list(_ items: [String]) -> String {
        guard let last = items.last else { return "" }
        guard items.count > 1 else { return last }
        return items.dropLast().joined(separator: ", ") + " and " + last
    }
}
