import Foundation

/// Which items a decide dialog shows: everything that waits in a profile, or only the items of
/// the screen it was opened from.
public enum DecideScope: Hashable, Sendable {
    /// Every deleted item and every environment that differs, of every kind.
    case everything
    /// The items of one screen: Chats, Scheduled Tasks or Environments.
    case part(SyncItems.Part)

    /// Whether the dialog shows this deleted item. A chat from a tool that wrote no kind is a
    /// chat; a kind this app does not know shows only with everything.
    public func shows(_ item: SyncPending.Chat) -> Bool {
        switch self {
        case .everything: true
        case .part(.chats): (item.kind ?? .chat) == .chat
        case .part(.tasks): item.kind == .task
        case .part(.environments): item.kind == .environment
        }
    }

    /// Whether the dialog shows this environment that differs between accounts.
    public func shows(_ conflict: SyncPending.Conflict) -> Bool {
        switch self {
        case .everything: true
        case .part(let part): part == .environments && conflict.kind == .environment
        }
    }

    /// The title, naming what the dialog is about and the profile: `Deleted chats in work`.
    /// For a whole profile it names the kinds that wait, as `SyncPending.deletedTitle` does.
    public func title(_ items: [SyncPending.Chat], conflicts: [SyncPending.Conflict], profile: String) -> String {
        let what = switch self {
        case .everything: SyncPending.deletedTitle(items, conflicts: conflicts)
        case .part(.chats): "Deleted chats"
        case .part(.tasks): "Deleted scheduled tasks"
        case .part(.environments): "Deleted environments"
        }
        return "\(what) in \(profile)"
    }

    /// Why Preview and Apply cannot run while nothing is chosen, for their tooltip.
    public var nothingChosenReason: String {
        switch self {
        case .everything: "Choose for at least one item first."
        case .part(.chats): "Choose for at least one chat first."
        case .part(.tasks): "Choose for at least one scheduled task first."
        case .part(.environments): "Choose for at least one environment first."
        }
    }
}

extension SyncDecision {
    /// The name on its part of the three-way choice.
    public var title: String {
        switch self {
        case .remove: "Remove"
        case .keep: "Keep"
        case .restore: "Put back"
        }
    }
}

extension SyncPending.Chat {
    /// Why `decision` cannot be chosen now, for the tooltip of its part of the choice; `nil`
    /// when it can. Keeping never waits; see `waits(for:)`.
    public func problem(for decision: SyncDecision) -> String? {
        guard waits(for: decision) else { return nil }
        if isEnvironment {
            return "Environments change only while the Claude app is quit. Keep works now."
        }
        return "The Claude app holds a list this \(noun) is in and would write it back. Quit the app, or switch it to another organization, to remove it."
    }

    /// Why part of the choice waits, for the line in the row; `nil` when nothing waits.
    /// `openAccount` is the name of the account the Claude app has open, when it lists the item.
    public func waitNote(openAccount: String?) -> String? {
        guard removeWaits else { return nil }
        if isEnvironment {
            return "Remove and Put back change the environments, and that needs the Claude app quit. Keep works now."
        }
        let open = openAccount.map { "The Claude app has \($0) open" } ?? "The Claude app is open with an account that lists it"
        return isTask
            ? "\(open) and would write its own list back. Quit it, or switch to another organization, to remove this task."
            : "\(open). Quit it, or switch to another organization, to remove this chat."
    }

    /// `chat`, `scheduled task`, `environment`, or `item` for a kind this app does not know.
    public var noun: String {
        switch kind ?? .chat {
        case .chat: "chat"
        case .task: "scheduled task"
        case .environment: "environment"
        case .unknown: "item"
        }
    }
}

/// What the user picked for each deleted item of a decide dialog. A pick that cannot be carried
/// out now, because the Claude app opened since, counts as not chosen.
public struct DeleteChoices: Hashable, Sendable {
    private var picked: [String: SyncDecision] = [:]

    public init(_ picked: [String: SyncDecision] = [:]) {
        self.picked = picked
    }

    /// The decision for an item, `nil` when none is chosen or the chosen one waits now.
    public func decision(for item: SyncPending.Chat) -> SyncDecision? {
        guard let decision = picked[item.id], !item.waits(for: decision) else { return nil }
        return decision
    }

    /// Chooses `decision` for an item, or clears the choice with `nil`. A decision that waits
    /// for the item is not taken.
    public mutating func set(_ decision: SyncDecision?, for item: SyncPending.Chat) {
        if let decision, item.waits(for: decision) { return }
        picked[item.id] = decision
    }

    /// Set All To: every item gets `decision`, except the ones where it waits, which keep their
    /// own choice.
    public mutating func setAll(_ decision: SyncDecision?, in items: [SyncPending.Chat]) {
        for item in items {
            set(decision, for: item)
        }
    }

    /// The decisions to carry out, by key.
    public func decisions(in items: [SyncPending.Chat]) -> [String: SyncDecision] {
        var decisions: [String: SyncDecision] = [:]
        for item in items {
            if let decision = decision(for: item) { decisions[item.id] = decision }
        }
        return decisions
    }

    /// `claude sync decide` for what is chosen; `nil` while nothing is.
    public func command(profile: String, items: [SyncPending.Chat]) -> WriteCommand<Report>? {
        let decisions = decisions(in: items)
        return decisions.isEmpty ? nil : CLI.decideSync(profile, decisions: decisions)
    }

    /// The items that cannot be fully decided now and have no choice yet.
    public func waiting(in items: [SyncPending.Chat]) -> Int {
        items.count { $0.removeWaits && decision(for: $0) == nil }
    }

    /// `2 of 3 chosen`, and `, 1 waits` when items with no choice wait for the Claude app.
    /// `nil` without items.
    public func footer(_ items: [SyncPending.Chat]) -> String? {
        guard !items.isEmpty else { return nil }
        let chosen = items.count { decision(for: $0) != nil }
        let waits = waiting(in: items)
        let text = "\(chosen) of \(items.count) chosen"
        return waits == 0 ? text : "\(text), \(waits) \(waits == 1 ? "waits" : "wait")"
    }

    /// `Apply`, `Apply 1 decision`, `Apply 4 decisions`.
    public func applyLabel(_ items: [SyncPending.Chat]) -> String {
        Self.applyLabel(decisions(in: items).count)
    }

    public static func applyLabel(_ count: Int) -> String {
        switch count {
        case 0: "Apply"
        case 1: "Apply 1 decision"
        default: "Apply \(count) decisions"
        }
    }

    /// `Applying 2 decisions…`.
    public static func applyingText(_ count: Int) -> String {
        count == 1 ? "Applying 1 decision\u{2026}" : "Applying \(count) decisions\u{2026}"
    }

    /// `2 decisions applied`.
    public static func appliedTitle(_ count: Int) -> String {
        count == 1 ? "1 decision applied" : "\(count) decisions applied"
    }
}

/// What a decide dialog says once its decisions are applied.
public enum DecideOutcome {
    /// The title of the green notice: `1 chat removed from 6 accounts, 1 kept in 5 accounts`,
    /// or `“Daily mail round” removed from 6 accounts` for one item. With `keepsOnly`, only
    /// what was kept: a removal or a put back may still wait for the Claude app then, and the
    /// report's warnings say so. `nil` when there is nothing to name.
    /// `name` turns `account/organization` members into a sentence of names.
    public static func summary(
        _ decided: [(item: SyncPending.Chat, decision: SyncDecision)],
        keepsOnly: Bool = false,
        name: ([String]) -> String
    ) -> String? {
        let shown = keepsOnly ? decided.filter { $0.decision == .keep } : decided
        guard !shown.isEmpty else { return nil }
        if shown.count == 1, let one = shown.first {
            let title = one.item.title.map { "\u{201C}\($0)\u{201D}" } ?? "1 \(one.item.noun)"
            return "\(title) \(phrase(one.decision, for: [one.item], name: name))"
        }
        // Of one kind, the kind is named once, at the start, and later parts only count.
        let oneKind = Set(shown.map { $0.item.kind ?? .chat }).count == 1
        var parts: [String] = []
        for decision in SyncDecision.allCases {
            let items = shown.filter { $0.decision == decision }.map(\.item)
            guard !items.isEmpty else { continue }
            let what = parts.isEmpty || !oneKind ? SyncPending.counted(items) : "\(items.count)"
            parts.append("\(what) \(phrase(decision, for: items, name: name))")
        }
        return parts.joined(separator: ", ")
    }

    /// `removed from 6 accounts`, `kept in Work`, `put back in Personal`. Where several items
    /// went, the accounts are left out: each item has its own.
    private static func phrase(_ decision: SyncDecision, for items: [SyncPending.Chat], name: ([String]) -> String) -> String {
        let verb = switch decision {
        case .remove: "removed from"
        case .keep: "kept in"
        case .restore: "put back in"
        }
        guard items.count == 1, let item = items.first else {
            return switch decision {
            case .remove: "removed"
            case .keep: "kept"
            case .restore: "put back"
            }
        }
        let accounts = decision == .restore ? item.deletedIn : item.listedIn
        return "\(verb) \(accounts.count == 1 ? name(accounts) : "\(accounts.count) accounts")"
    }

    /// The line under that title: what did not change, or what a change means.
    public static func detail(_ decided: [(item: SyncPending.Chat, decision: SyncDecision)], keepsOnly: Bool = false, profile: String) -> String? {
        let shown = keepsOnly ? decided.filter { $0.decision == .keep } : decided
        guard !shown.isEmpty else { return nil }
        if shown.contains(where: { ($0.item.kind ?? .chat) == .chat }) {
            return "The chats themselves stay on this Mac: only the chat lists in the Claude app changed."
        }
        let removedTasks = shown.filter { $0.item.isTask && $0.decision == .remove }
        if !removedTasks.isEmpty {
            return removedTasks.count == 1
                ? "It no longer runs in any account of \(profile)."
                : "They no longer run in any account of \(profile)."
        }
        if shown.contains(where: { $0.item.isEnvironment && $0.decision != .keep }) {
            return "A backup from before this change is kept. Restore backup puts it back."
        }
        if shown.allSatisfy({ $0.decision == .keep }) {
            return shown.count == 1 ? "You are not asked about it again." : "You are not asked about them again."
        }
        return nil
    }
}

extension SyncPending.Conflict {
    /// The title of the dialog that compares its versions.
    public var compareDialogTitle: String {
        "Compare \(title)"
    }

    /// The notice in the body of that dialog: whether the accounts agreed at an earlier sync.
    /// Nothing with one version, which has nothing to compare.
    public var agreementLine: String? {
        guard !hasOneVersion else { return nil }
        guard agreedBefore else {
            return "Chatkeep has not synced it before, so it cannot tell which version you changed."
        }
        return whyItWaits
    }

    /// The choice that leaves every account as it is. With one version it stays out of the
    /// accounts that do not have it.
    public var keepApartTitle: String {
        hasOneVersion ? "Keep it out of those accounts" : "Keep them apart"
    }

    /// The orange notice about other environments a pick changes: `This can also change “api
    /// tests”, “web” and 2 more`. With one version the pick is that version, so it does change
    /// them. `nil` when it changes none.
    public var alsoChangesTitle: String? {
        guard !alsoChanges.isEmpty else { return nil }
        let names = NameList.sentence(alsoChanges.map { "\u{201C}\($0)\u{201D}" })
        return hasOneVersion ? "This also changes \(names)" : "This can also change \(names)"
    }

    /// The text of that notice.
    public var alsoChangesText: String {
        let start = alsoChanges.count == 1 ? "It starts" : "They start"
        return "\(start) in the same folder, and the Claude app keeps one model and effort per folder."
    }

    /// Why Use This Version cannot run, for its tooltip; `nil` when it can. `picked` is the
    /// index of the picked version.
    public func useProblem(picked: Int?) -> String? {
        if waits {
            return "Environments change only while the Claude app is quit. Quit it and choose again. \(keepApartTitle) works now."
        }
        guard let picked, versions.indices.contains(picked) else { return "Click a version first." }
        return nil
    }

    /// The `account/organization` members that get version `index` when it is used: every member
    /// of the profile that does not hold it, except the ones that deleted the environment. Without
    /// the profile's members, the members of the other versions.
    public func receivers(of index: Int, profileMembers: [String]?, deletedIn: [String] = []) -> [String] {
        guard versions.indices.contains(index) else { return [] }
        let holding = Set(versions[index].accounts)
        guard let profileMembers else {
            return versions.enumerated().filter { $0.offset != index }.flatMap(\.element.accounts)
        }
        return profileMembers.filter { !holding.contains($0) && !deletedIn.contains($0) }
    }

    /// How many accounts get version `index`, for `receiversLine(_:)`. An environment belongs to
    /// the account, not to an organization of it, so the organizations of one account count once.
    public func receivingAccounts(of index: Int, profileMembers: [String]?, deletedIn: [String] = []) -> Int {
        Self.accountCount(receivers(of: index, profileMembers: profileMembers, deletedIn: deletedIn))
    }

    /// The number of accounts among `account/organization` members.
    public static func accountCount(_ members: [String]) -> Int {
        Set(members.map { $0.split(separator: "/", maxSplits: 1).first.map(String.init) ?? $0 }).count
    }

    /// `3 accounts get this version`; `nil` when no account would.
    public static func receiversLine(_ count: Int) -> String? {
        switch count {
        case 0: nil
        case 1: "1 account gets this version"
        default: "\(count) accounts get this version"
        }
    }
}

/// A warning line of a report as a notice: what happened as the title, what to do as the text.
/// `1 removal waits for the Claude app; quit the app and decide again` becomes `1 removal waits
/// for the Claude app` and `Quit the app and decide again.`
public enum WarningNotice {
    public static func split(_ line: String) -> (title: String, text: String) {
        let trimmed = line.trimmingCharacters(in: .whitespaces)
        let cut = [trimmed.range(of: "; "), trimmed.range(of: ": ")].compactMap(\.self).min { $0.lowerBound < $1.lowerBound }
        guard let cut else { return (sentence(trimmed, period: false), "") }
        let title = String(trimmed[..<cut.lowerBound])
        let text = String(trimmed[cut.upperBound...])
        return (sentence(title, period: false), sentence(text, period: true))
    }

    /// Starts with a capital and, for a text, ends with a period.
    private static func sentence(_ text: String, period: Bool) -> String {
        guard let first = text.first else { return text }
        let capital = first.uppercased() + text.dropFirst()
        guard period, let last = capital.last, !".!?".contains(last) else { return capital }
        return capital + "."
    }
}
