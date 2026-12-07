import Foundation

/// The fields of Add Connector and Rename, checked as the tool checks them, so a mistake shows
/// under its field before anything runs.
public enum GatewayForm {
    /// The longest name the tool takes.
    public static let longestName = 100

    /// Why `name` cannot be used; `nil` when it can, and for an empty field, which only keeps
    /// the button off. `except` is the connector being renamed.
    public static func nameProblem(_ name: String, in list: GatewayList?, except key: String? = nil) -> String? {
        let name = name.trimmingCharacters(in: .whitespaces)
        guard !name.isEmpty else { return nil }
        if name.count > longestName || name.contains(where: \.isNewline) {
            return "Use at most \(longestName) characters, on one line."
        }
        let taken = list?.connectors.contains { $0.key != key && $0.name.caseInsensitiveCompare(name) == .orderedSame } == true
        return taken ? "Another connector has this name." : nil
    }

    /// Why `address` cannot be added; `nil` when it can, and for an empty field.
    public static func addressProblem(_ address: String, in list: GatewayList?) -> String? {
        let address = address.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !address.isEmpty else { return nil }
        guard let parts = URLComponents(string: address), let scheme = parts.scheme?.lowercased(), let host = parts.host, !host.isEmpty else {
            return "Start the address with https://."
        }
        let local = ["127.0.0.1", "::1", "[::1]", "localhost"].contains(host.lowercased())
        guard scheme == "https" || (scheme == "http" && local) else {
            return "Start the address with https://."
        }
        if parts.user != nil || parts.password != nil || parts.fragment != nil {
            return "Leave out a user name, a password and a part after #."
        }
        if let owner = GatewayAddress.owner(of: address, in: list) {
            return "This address is in the list already, as \(owner.name)."
        }
        return nil
    }

    /// A name as the tool gets it: without spaces around it.
    public static func cleaned(_ text: String) -> String {
        text.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

/// What went wrong when a connector was added, and where the dialog shows it.
public enum GatewayAddFailure: Sendable, Hashable {
    /// Under the Address field.
    case address(String)
    /// Under the Name field.
    case name(String)
    /// Nothing answers at the address.
    case nothingAnswers
    /// Anything else: the tool's own sentence shows in a notice.
    case other

    public init(_ error: ChatkeepError, address: String, list: GatewayList?) {
        switch GatewayRefusal(error) {
        case .badAddress:
            self = .address(GatewayForm.addressProblem(address, in: nil) ?? "Start the address with https://.")
        case .duplicateAddress:
            self = .address(GatewayAddress.owner(of: address, in: list).map { "This address is in the list already, as \($0.name)." }
                ?? "This address is in the list already.")
        case .nameTaken:
            self = .name("Another connector has this name.")
        case .badName:
            self = .name("Use at most \(GatewayForm.longestName) characters, on one line.")
        case .unreachable:
            self = .nothingAnswers
        default:
            self = .other
        }
    }
}

/// How a sign-in in the browser ended, for the dialog that waits for it.
public enum GatewaySignInOutcome: Sendable, Hashable {
    /// The user or the service said no.
    case refused
    /// Nothing came back from the browser in time.
    case timedOut
    /// The service has no sign-in Chatkeep can do: it needs a key instead.
    case needsKey
    case unreachable
    /// Anything else: the tool's own sentence shows.
    case other

    public init(_ error: ChatkeepError) {
        self = switch GatewayRefusal(error) {
        case .signInRefused: .refused
        case .signInTimeout: .timedOut
        case .noSignIn: .needsKey
        case .unreachable: .unreachable
        default: .other
        }
    }

    /// The title and sentence of the notice in the dialog; `nil` where the tool's words show,
    /// and for `needsKey`, which opens the key dialog instead.
    public func words(name: String) -> (title: String, text: String)? {
        switch self {
        case .refused:
            ("\(name) refused the sign-in", "Nothing changed. Sign in again and allow Chatkeep on its page.")
        case .timedOut:
            ("No answer came back", "The sign-in page was open for \(GatewaySignInWait.words) without an answer.")
        case .unreachable:
            ("\(name) does not answer", "Check the internet connection of this Mac and try again.")
        case .needsKey, .other:
            nil
        }
    }
}

/// What went wrong when a key was saved, and where the dialog shows it.
public enum GatewayKeyFailure: Sendable, Hashable {
    /// Under the Key field.
    case key(String)
    case unreachable
    /// Anything else: the tool's own sentence shows in a notice.
    case other

    public init(_ error: ChatkeepError, name: String) {
        self = switch GatewayRefusal(error) {
        case .keyRefused: .key("\(name) does not accept this key.")
        case .badKey: .key("Paste the key as \(name) gave it, without spaces or line breaks.")
        case .unreachable: .unreachable
        default: .other
        }
    }

    /// The key as it goes on stdin: without spaces or line breaks around it, as pasted keys
    /// often have.
    public static func input(_ key: String) -> Data? {
        let key = key.trimmingCharacters(in: .whitespacesAndNewlines)
        return key.isEmpty ? nil : Data(key.utf8)
    }
}

/// The checkboxes of Choose Tools: which tools are on, and what Save does with them.
public struct GatewayToolChoice: Sendable, Hashable {
    public let connector: GatewayConnector
    /// The names, on the server, of the tools that are on.
    public var on: Set<String>

    public init(_ connector: GatewayConnector) {
        self.connector = connector
        on = Set(connector.tools.filter(\.enabled).map(\.name))
    }

    public var noneOn: Bool { on.isEmpty }

    /// With no tool on, Save switches the connector off and keeps the choice it had, so
    /// switching it on again brings those tools back.
    public var saveTitle: String { noneOn ? "Save and Switch Off" : "Save" }

    public func isOn(_ tool: GatewayConnector.Tool) -> Bool { on.contains(tool.name) }

    public mutating func set(_ tool: GatewayConnector.Tool, on value: Bool) {
        if value { on.insert(tool.name) } else { on.remove(tool.name) }
    }

    /// What Save runs; `nil` when nothing changes.
    public var command: WriteCommand<GatewayReport>? {
        if noneOn {
            return connector.enabled ? CLI.switchGatewayConnector(connector.key, on: false) : nil
        }
        let was = Set(connector.tools.filter(\.enabled).map(\.name))
        guard on != was else { return nil }
        let all = connector.tools.allSatisfy { on.contains($0.name) }
        return CLI.chooseGatewayTools(connector.key, only: all ? nil : connector.tools.map(\.name).filter(on.contains))
    }
}

/// To Do in Claude with the gateway: a connector that goes through Chatkeep needs no step to
/// add it to an account, and an account that also connects it in Claude itself gets a step to
/// remove it there.
public enum GatewayTodo {
    public static func adjust(_ todo: TodoList, gateway: GatewayList?, app: GatewayAppState?, signedIn: (String) -> Bool) -> TodoList {
        guard let gateway else { return todo }
        let addresses = gateway.connectors.map(\.urlShown)
        var accounts = todo.accounts.map { account in
            var account = account
            account.items.removeAll { item in
                guard item.action == .add, item.kind == .connector, let url = item.url else { return false }
                return addresses.contains { GatewayAddress.same($0, url) }
            }
            return account
        }
        for connector in gateway.connectors {
            guard let app, !ConnectorCells.twiceIn(connector, app: app, label: { $0 }).isEmpty else { continue }
            for also in connector.alsoInClaude {
                let step = removeStep(also, of: connector)
                if let index = accounts.firstIndex(where: { $0.member == also.member }) {
                    let known = accounts[index].items.contains { $0.action == .remove && $0.kind == .connector && $0.name == also.name }
                    if !known { accounts[index].items.append(step) }
                } else {
                    let ids = also.member.split(separator: "/", maxSplits: 1).map(String.init)
                    accounts.append(TodoList.Account(
                        account: ids.first ?? also.member,
                        organization: ids.count > 1 ? ids[1] : "",
                        member: also.member,
                        label: also.label,
                        signedIn: signedIn(also.member),
                        items: [step]
                    ))
                }
            }
        }
        return TodoList(accounts: accounts, unknownAccounts: todo.unknownAccounts)
    }

    static func removeStep(_ also: GatewayConnector.AlsoIn, of connector: GatewayConnector) -> TodoList.Item {
        TodoList.Item(
            action: .remove,
            kind: .connector,
            name: also.name,
            url: connector.urlShown,
            urlMasked: connector.urlMasked,
            reason: "It goes through Chatkeep now, so its tools show twice.",
            steps: "Customize, Connectors, open \(also.name), then remove it from its menu.",
            webUrl: ClaudeSettingsPage.connectors.webURL.absoluteString,
            appUrl: ClaudeSettingsPage.connectors.appURL.absoluteString
        )
    }
}

/// Why Chatkeep could not be added to the Claude app, in words for the notice in the dialog.
public enum GatewayInstallFailure {
    public static func words(_ error: ChatkeepError) -> (title: String, text: String) {
        switch GatewayRefusal(error) {
        case .noDesktopApp:
            ("The Claude app was not found on this Mac", "Install the Claude app, then try again.")
        case .configUnreadable:
            ("Chatkeep cannot read the settings of the Claude app", "Nothing changed. Their file is not in a form Chatkeep can read.")
        default:
            (error.message, error.plainHint ?? "")
        }
    }
}

/// The field of Change Port, checked as the tool checks it.
public enum GatewayPortForm {
    public static let lowest = 1024
    public static let highest = 65535
    /// The port the tool picks for a new address.
    public static let usual = 47600

    /// The port typed, when the address can use it.
    public static func port(_ text: String) -> Int? {
        guard let port = Int(text.trimmingCharacters(in: .whitespaces)), (lowest...highest).contains(port) else { return nil }
        return port
    }

    /// Why `text` cannot be used; `nil` when it can, and for an empty field, which only keeps
    /// the button off.
    public static func problem(_ text: String) -> String? {
        let text = text.trimmingCharacters(in: .whitespaces)
        guard !text.isEmpty, port(text) == nil else { return nil }
        return "Use a whole number from \(lowest) to \(highest)."
    }

    /// Under the field, after the tool found the port in use.
    public static func takenProblem(_ port: Int) -> String {
        "Another program uses port \(port). Pick another one."
    }
}

/// Why a change to the address failed, in words for a notice on the page or in a dialog. The
/// key is never in them.
public enum GatewayAddressFailure: Sendable, Hashable {
    case portTaken
    /// The file that holds the address cannot be read: a new address replaces it.
    case unreadable
    /// Anything else: the tool's own sentence shows, with any key in it hidden.
    case other

    public init(_ error: ChatkeepError) {
        self = switch GatewayRefusal(error) {
        case .portTaken: .portTaken
        case .addressUnreadable: .unreadable
        default: .other
        }
    }

    public static func words(_ error: ChatkeepError) -> (title: String, text: String) {
        switch Self(error) {
        case .portTaken:
            return ("Another program uses the port of the address", "Nothing changed. Pick another port.")
        case .unreadable:
            return ("Chatkeep cannot read its address", "Its file is damaged. Make a new address; the old one stops working.")
        case .other:
            let safe = GatewayAddressKey.redact(error)
            return (safe.message, safe.plainHint ?? "")
        }
    }

    /// The button of the notice, which leads to the fix; `nil` where Try Again fits.
    public var actionTitle: String? {
        switch self {
        case .portTaken: "Change Port…"
        case .unreadable: "New Address…"
        case .other: nil
        }
    }
}
