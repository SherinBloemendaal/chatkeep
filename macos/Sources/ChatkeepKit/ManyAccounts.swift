import Foundation

/// Account names in a sentence when there may be dozens: the first two by name, the rest
/// counted. `Work`, `Work and Personal`, `Work, Acme team and 4 more`.
public enum NameList {
    /// How many names a sentence spells out before it counts the rest.
    public static let named = 2

    public static func sentence(_ names: [String]) -> String {
        guard names.count > named else { return Words.list(names) }
        return names.prefix(named).joined(separator: ", ") + " and \(names.count - named) more"
    }
}

/// The label of an account where one account has several organizations: `Work (Acme)`, `Work
/// (Home)`. A name belongs to the account, so only the organization tells them apart. It goes by
/// its name when the tool knows it; otherwise the organizations are numbered, `Work
/// (organization 1)`, in the order of their organization ids, among every account the app knows,
/// so each screen shows the same label. An account with one organization keeps its label as it
/// is.
public struct AccountLabels: Sendable {
    /// The organizations of each account that has more than one, sorted.
    private let organizations: [String: [String]]
    /// The names of organizations, by organization id.
    private let organizationNames: [String: String]

    /// `members` are `account/organization` values; repeats count once.
    public init(members: [String], organizationNames: [String: String] = [:]) {
        var found: [String: Set<String>] = [:]
        for member in members {
            guard let (account, organization) = Self.split(member) else { continue }
            found[account, default: []].insert(organization)
        }
        organizations = found.filter { $0.value.count > 1 }.mapValues { $0.sorted() }
        self.organizationNames = organizationNames
    }

    public func label(_ base: String, member: String) -> String {
        guard let (account, organization) = Self.split(member),
              let all = organizations[account],
              let index = all.firstIndex(of: organization)
        else { return base }
        // Two organizations of one account with the same name are numbered: the name would not
        // tell them apart.
        if let name = organizationNames[organization], all.count(where: { organizationNames[$0] == name }) == 1 {
            return "\(Self.withoutOrganization(base, named: name)) (\(name))"
        }
        let known = organizationNames[organization].map { Self.withoutOrganization(base, named: $0) }
        return "\(known ?? Self.withoutOrganizationID(base)) (organization \(index + 1))"
    }

    /// The tool adds the name of the organization itself where it knows it, as in `Work (Acme)`.
    /// That part goes, so the app does not show it twice.
    static func withoutOrganization(_ label: String, named name: String) -> String {
        let suffix = " (\(name))"
        guard label.hasSuffix(suffix), label.count > suffix.count else { return withoutOrganizationID(label) }
        return String(label.dropLast(suffix.count))
    }

    /// The tool tells the organizations of one account apart by the start of their id, as in
    /// `Work (org 3ab1ac9b)`. The app numbers them instead, so that part goes.
    static func withoutOrganizationID(_ label: String) -> String {
        guard label.hasSuffix(")"), let open = label.range(of: " (org ", options: .backwards) else { return label }
        let id = label[open.upperBound...].dropLast()
        guard !id.isEmpty, id.allSatisfy(\.isHexDigit) else { return label }
        return String(label[..<open.lowerBound])
    }

    private static func split(_ member: String) -> (String, String)? {
        let parts = member.split(separator: "/", omittingEmptySubsequences: false)
        guard parts.count == 2, !parts[0].isEmpty, !parts[1].isEmpty else { return nil }
        return (String(parts[0]), String(parts[1]))
    }
}

/// Every `account/organization` any loaded list knows (accounts, profiles, sync items,
/// connectors, plugins, To Do), in one place, so every screen numbers the organizations of an
/// account from the same set: a label never differs between screens, whatever order the lists
/// load in. Each list registers a source; the labels are read from all of them together.
@MainActor
public final class KnownMembers {
    private var sources: [() -> [String]] = []
    private var nameSources: [() -> [String: String]] = []

    public init() {}

    public func register(_ source: @escaping () -> [String]) {
        sources.append(source)
    }

    /// A list that knows names of organizations, by organization id.
    public func registerOrganizationNames(_ source: @escaping () -> [String: String]) {
        nameSources.append(source)
    }

    /// The labels of the members known now. A table asks for them once per account per row, so
    /// they are only worked out again when the members or the names changed.
    public var labels: AccountLabels {
        let members = sources.flatMap { $0() }
        let names = nameSources.reduce(into: [String: String]()) { names, source in
            names.merge(source()) { known, _ in known }
        }
        if let last, last.members == members, last.names == names { return last.labels }
        let labels = AccountLabels(members: members, organizationNames: names)
        last = (members, names, labels)
        return labels
    }

    private var last: (members: [String], names: [String: String], labels: AccountLabels)?
}

/// What is known about who an account is, for the tooltip of its label.
public enum AccountIdentity {
    /// The person's name and the e-mail address. A name the user gave the account says who it
    /// is already, so the person's name is left out then.
    public static func tooltip(name: String?, fullName: String?, email: String?) -> String {
        let named = name?.trimmingCharacters(in: .whitespaces).isEmpty == false
        let parts = [named ? nil : fullName, email].compactMap(\.self)
        return parts.isEmpty ? "Unknown e-mail address" : parts.joined(separator: ", ")
    }

    /// Organization names by id, from rows that each name one organization.
    public static func organizationNames(_ rows: [(organization: String?, name: String?)]) -> [String: String] {
        rows.reduce(into: [:]) { names, row in
            if let organization = row.organization, let name = row.name { names[organization] = name }
        }
    }
}

/// One run at a time, such as a save that Return and a click could both start.
public struct InFlight: Sendable {
    public private(set) var isRunning = false

    public init() {}

    /// Starts a run; `false` while one runs already.
    public mutating func start() -> Bool {
        guard !isRunning else { return false }
        isRunning = true
        return true
    }

    public mutating func finish() {
        isRunning = false
    }
}

/// Picking accounts in a dialog: the search over what each row shows, Select All on what the
/// search shows, and the count of what is picked.
public enum AccountPicking {
    /// Whether an account matches every word of the search, each word in the label the row
    /// shows (`label`, with the organization in words where that tells accounts apart), its name
    /// or its e-mail address, ignoring case and accents. Ids are not searched: the rows do not
    /// show them. An empty search matches every account.
    public static func matches(_ account: Account, search: String, label: String? = nil) -> Bool {
        let words = search.split(whereSeparator: \.isWhitespace).map(String.init)
        guard !words.isEmpty else { return true }
        let fields = [label ?? account.label, account.name, account.email].compactMap(\.self)
        return words.allSatisfy { word in
            fields.contains { $0.range(of: word, options: [.caseInsensitive, .diacriticInsensitive]) != nil }
        }
    }

    /// The line under an account in a picker. Ids are not shown: the e-mail address goes under a
    /// name the user gave, nothing goes under an address that is the name already, and when an
    /// unnamed account shares its address with another one, the line says to name it, since only
    /// a name tells them apart.
    public static func detail(_ account: Account, among accounts: [Account]) -> String? {
        guard let email = account.email else { return "Unknown e-mail address" }
        if account.name?.trimmingCharacters(in: .whitespaces).isEmpty == false, account.label != email {
            return email
        }
        let shared = accounts.contains { $0.member != account.member && $0.email == email && $0.name == nil }
        return shared ? "Another account has this e-mail address. Name it to tell them apart." : nil
    }

    /// The accounts the search shows, in their own order.
    public static func filter(_ accounts: [Account], search: String, label: (Account) -> String = \.label) -> [Account] {
        accounts.filter { matches($0, search: search, label: label($0)) }
    }

    /// Select All: every shown account is added to what is picked, and what the search hides
    /// stays as it was.
    public static func selectingAll(_ shown: [Account], in picked: Set<String>) -> Set<String> {
        picked.union(shown.map(\.member))
    }

    /// Why Select All cannot run now, for its tooltip; `nil` when it can.
    public static func selectAllProblem(_ shown: [Account], picked: Set<String>, search: String) -> String? {
        if shown.isEmpty {
            return search.trimmingCharacters(in: .whitespaces).isEmpty
                ? "There is no account to select."
                : "No account matches the search."
        }
        return shown.allSatisfy { picked.contains($0.member) } ? "Every account in the list is already selected." : nil
    }

    /// `5 of 7 selected`: what is picked out of every account the dialog offers, whatever the
    /// search shows. A pick that is no longer offered does not count.
    public static func summary(picked: Set<String>, among choices: [Account]) -> String {
        let count = choices.count { picked.contains($0.member) }
        return "\(count) of \(choices.count) selected"
    }
}

/// Which To Do cards start unfolded. One or two accounts all show their steps; with more, one
/// card is unfolded and the others fold to a single row.
public enum TodoFolding {
    /// Up to this many accounts no card folds.
    public static let alwaysUnfolded = 2

    /// Whether the cards of these accounts can fold at all.
    public static func folds(_ accounts: [TodoList.Account]) -> Bool {
        accounts.count > alwaysUnfolded
    }

    /// The members whose card starts unfolded: every one up to two accounts, else the account
    /// the Claude app has open when it is in the list, else the first one.
    public static func initiallyUnfolded(_ accounts: [TodoList.Account], openAccount: String?) -> Set<String> {
        guard folds(accounts) else { return Set(accounts.map(\.member)) }
        if let openAccount, accounts.contains(where: { $0.member == openAccount }) {
            return [openAccount]
        }
        return accounts.first.map { [$0.member] } ?? []
    }
}
