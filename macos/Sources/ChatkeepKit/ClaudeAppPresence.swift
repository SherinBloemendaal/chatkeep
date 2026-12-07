import Foundation

/// What the Claude app does with one account, for the Claude App column of the Accounts screen.
/// It comes from whether the app is signed in with the account and from `data.app` of
/// `claude accounts ls`, which an older tool leaves out.
public enum ClaudeAppPresence: Hashable, Sendable {
    /// The app runs and has this account and organization open.
    case openNow
    /// The app runs, is signed in with this account, and has another organization open.
    case signedInNotOpen
    /// The app is signed in with this account, but it is quit.
    case appQuit
    /// The app is not signed in with this account.
    case signedOut
    /// The app is signed in with this account, and what it has open is not known: it runs and its
    /// log does not say, or the tool is too old to tell.
    case signedIn

    public static func of(member: String, signedIn: Bool, app: AccountList.App?) -> Self {
        if let open = ClaudeAppOpen.account(app), open == member { return .openNow }
        guard signedIn else { return .signedOut }
        // From an older tool, or when the running programs could not be read: not known.
        guard let running = app?.running else { return .signedIn }
        guard running else { return .appQuit }
        return ClaudeAppOpen.account(app) == nil ? .signedIn : .signedInNotOpen
    }

    public static func of(_ account: Account, app: AccountList.App?) -> Self {
        of(member: account.member, signedIn: account.signedIn, app: app)
    }

    /// The words in the column.
    public var text: String {
        switch self {
        case .openNow: "Open now"
        case .signedInNotOpen: "Signed in, not open"
        case .appQuit: "App is quit"
        case .signedOut: "Signed out"
        case .signedIn: "Signed in"
        }
    }

    /// Only the open account stands out, as a chip; the others are plain grey words.
    public var isHighlighted: Bool { self == .openNow }

    /// The tooltip of the column.
    public var help: String {
        switch self {
        case .openNow: "The Claude app has this account open."
        case .signedInNotOpen: "The Claude app is signed in with this account, but has another organization open."
        case .appQuit: "The Claude app is signed in with this account, but the app is quit."
        case .signedOut: "The Claude app is not signed in with this account."
        case .signedIn: "The Claude app is signed in with this account."
        }
    }
}

/// The account the Claude app has open, when that is beyond doubt.
public enum ClaudeAppOpen {
    /// The `account/organization` the app has open; `nil` while it is quit, when it is not known,
    /// and when the tool is too old to say.
    public static func account(_ app: AccountList.App?) -> String? {
        guard let app, app.running == true, app.openKnown else { return nil }
        return app.open
    }

    /// Whether the app is quit for sure. An older tool does not say, so that is not quit.
    public static func isQuit(_ app: AccountList.App?) -> Bool {
        app?.running == false
    }
}

/// The state chip on a card of To Do in Claude: whether Open in Claude shows this account.
public enum TodoAccountState: Hashable, Sendable {
    /// The Claude app runs with this account open.
    case openNow
    /// The app is signed in with this account and what it has open is not known.
    case signedIn
    /// Open in Claude would show another account, or the app is quit.
    case switchFirst

    public static func of(member: String, signedIn: Bool, app: AccountList.App?) -> Self {
        // From an older tool, or when the running programs could not be read: not known.
        guard let app, let running = app.running else { return signedIn ? .signedIn : .switchFirst }
        guard running else { return .switchFirst }
        if let open = ClaudeAppOpen.account(app) { return open == member ? .openNow : .switchFirst }
        return signedIn ? .signedIn : .switchFirst
    }

    public static func of(_ account: TodoList.Account, app: AccountList.App?) -> Self {
        of(member: account.member, signedIn: account.signedIn, app: app)
    }

    /// The words on the chip.
    public var text: String {
        switch self {
        case .openNow: "Open in the Claude app now"
        case .signedIn: "Signed in"
        case .switchFirst: "Switch to this account first"
        }
    }

    /// Whether Open in Claude shows this account's settings.
    public var opensThisAccount: Bool { self != .switchFirst }

    /// The tooltip of the chip.
    public func help(label: String, app: AccountList.App?) -> String {
        switch self {
        case .openNow:
            "The Claude app has this account open, so Open in Claude shows its settings."
        case .signedIn:
            "The Claude app is signed in with this account, so Open in Claude shows its settings."
        case .switchFirst where ClaudeAppOpen.isQuit(app):
            "The Claude app is quit. Open in Claude starts it; switch to \(label) there before you click Connect."
        case .switchFirst:
            "The pages open for the account the Claude app has open. Switch to \(label) in the Claude app or in the browser first."
        }
    }
}

/// The notice at the top of To Do in Claude.
public enum TodoBanner {
    public static let usual = "Connectors of Anthropic and plugins belong to an account. Adding and connecting your own services is done on Connectors, once for every account."
    public static let quit = "The Claude app is quit. Open in Claude starts it; switch to the account named on the card before you click Connect."

    /// `1 step is left for you in Claude`; over more than one account it says how many:
    /// `3 steps are left for you in Claude, in 2 accounts`.
    public static func title(steps: Int, accounts: Int) -> String {
        let title = steps == 1 ? "1 step is left for you in Claude" : "\(steps) steps are left for you in Claude"
        return accounts > 1 ? "\(title), in \(accounts) accounts" : title
    }

    /// Whether the notice says the Claude app is quit.
    public static func showsQuit(app: AccountList.App?) -> Bool {
        ClaudeAppOpen.isQuit(app)
    }

    /// The text of the notice: that the app is quit, else what Chatkeep can and cannot do.
    public static func text(app: AccountList.App?) -> String {
        showsQuit(app: app) ? quit : usual
    }
}
