import Foundation

/// `claude gateway`: Chatkeep as one MCP server at an address on this Mac, with the user's own
/// connectors behind it. Values go in `--option=value` form and the connector's key behind
/// `--`, so a value that starts with a dash is never read as a flag. A key for `set-key` never
/// stands in the arguments: it goes on stdin (`ChatkeepRunner.run(_:input:)`).
extension CLI {
    public static func gateway() -> Command<GatewayList> {
        Command(Arguments(words: ["claude", "gateway", "ls"]), changesData: false)
    }

    /// Asks every connector that can be used for its tools, or only `key`. It writes the lists
    /// it got, so it is never stopped halfway.
    public static func refreshGateway(_ key: String? = nil) -> Command<GatewayRefresh> {
        Command(Arguments(words: ["claude", "gateway", "refresh"], positionals: key.map { [$0] } ?? []), changesData: true)
    }

    /// Without `auth`, the tool asks the server whether it needs a sign-in.
    public static func addGatewayConnector(name: String, url: String, auth: GatewayAuth? = nil) -> WriteCommand<GatewayReport> {
        var options = ["--name=\(name)", "--url=\(url)"]
        if let auth { options.append("--auth=\(auth.rawValue)") }
        return WriteCommand(arguments: Arguments(words: ["claude", "gateway", "add"], options: options))
    }

    public static func renameGatewayConnector(_ key: String, to name: String) -> WriteCommand<GatewayReport> {
        WriteCommand(arguments: Arguments(words: ["claude", "gateway", "rename"], options: ["--name=\(name)"], positionals: [key]))
    }

    public static func removeGatewayConnector(_ key: String) -> WriteCommand<GatewayReport> {
        gatewayWrite("remove", key)
    }

    /// Whether the connector's tools are handed on. Off keeps its sign-in.
    public static func switchGatewayConnector(_ key: String, on: Bool) -> WriteCommand<GatewayReport> {
        gatewayWrite(on ? "on" : "off", key)
    }

    /// Exactly these tools on (by their name on the server) and every other one off; `nil`
    /// switches every tool on, also the ones the server adds later.
    public static func chooseGatewayTools(_ key: String, only names: [String]?) -> WriteCommand<GatewayReport> {
        let options: [String] = switch names {
        case nil: ["--all"]
        case let names? where names.isEmpty: ["--only"]
        case let names?: names.map { "--only=\($0)" }
        }
        return WriteCommand(arguments: Arguments(words: ["claude", "gateway", "tools"], options: options, positionals: [key]))
    }

    /// Signs in in the browser and waits up to `wait` seconds. Stopping it leaves the connector
    /// as it was, so the real run may be stopped.
    public static func signInGateway(_ key: String, wait: Int = GatewaySignInWait.seconds) -> WriteCommand<GatewayReport> {
        var command = WriteCommand<GatewayReport>(
            arguments: Arguments(words: ["claude", "gateway", "sign-in"], options: ["--wait=\(wait)"], positionals: [key])
        )
        command.stoppable = true
        return command
    }

    /// Keeps a key for the connector. The key goes on stdin.
    public static func setGatewayKey(_ key: String) -> WriteCommand<GatewayReport> {
        gatewayWrite("set-key", key)
    }

    public static func signOutGateway(_ key: String) -> WriteCommand<GatewayReport> {
        gatewayWrite("sign-out", key)
    }

    /// The gateway's own address and its background service. The answer holds the key: it is
    /// kept in memory only.
    public static func gatewayAddress() -> Command<GatewayAddressState> {
        Command(Arguments(words: ["claude", "gateway", "address", "show"]), changesData: false)
    }

    /// Makes the address when there is none and keeps it answering in the background. When it
    /// runs already it is started again, so this chatkeep takes over after an update.
    public static func turnOnGatewayAddress() -> WriteCommand<GatewayAddressReport> {
        addressWrite("on")
    }

    /// Stops answering in the background. The address is kept.
    public static func turnOffGatewayAddress() -> WriteCommand<GatewayAddressReport> {
        addressWrite("off")
    }

    /// A new key: the old address stops working at once.
    public static func newGatewayAddress() -> WriteCommand<GatewayAddressReport> {
        addressWrite("new")
    }

    /// The same key on another port, from `GatewayPortForm.lowest` to `highest`.
    public static func gatewayAddressPort(_ port: Int) -> WriteCommand<GatewayAddressReport> {
        WriteCommand(arguments: Arguments(words: ["claude", "gateway", "address", "port"], positionals: [String(port)]))
    }

    /// The newest `last` requests that reached the address, newest first. `connector` (a name or
    /// a key) keeps only the requests about it; `failedOnly` only the ones that did not work.
    public static func gatewayLog(last: Int, connector: String? = nil, failedOnly: Bool = false) -> Command<GatewayTrafficLog> {
        var options = ["--last=\(max(last, 1))"]
        if let connector { options.append("--connector=\(connector)") }
        if failedOnly { options.append("--failed") }
        return Command(Arguments(words: ["claude", "gateway", "log"], options: options), changesData: false)
    }

    /// Empties the log of requests. No copy is kept.
    public static func clearGatewayLog() -> WriteCommand<Report> {
        WriteCommand(arguments: Arguments(words: ["claude", "gateway", "log", "clear"]))
    }

    private static func addressWrite(_ word: String) -> WriteCommand<GatewayAddressReport> {
        WriteCommand(arguments: Arguments(words: ["claude", "gateway", "address", word]))
    }

    private static func gatewayWrite(_ word: String, _ key: String) -> WriteCommand<GatewayReport> {
        WriteCommand(arguments: Arguments(words: ["claude", "gateway", word], positionals: [key]))
    }
}

/// How long a sign-in waits for the browser: the tool's own default.
public enum GatewaySignInWait {
    public static let seconds = 420

    /// `7 minutes`, for the sentence after a sign-in that timed out.
    public static var words: String {
        let minutes = seconds / 60
        return minutes == 1 ? "1 minute" : "\(minutes) minutes"
    }
}
