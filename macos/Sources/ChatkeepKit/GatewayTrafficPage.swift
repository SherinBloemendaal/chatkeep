import Foundation

/// Which requests the traffic sheet asks the tool for.
public enum GatewayTrafficFilter: String, Sendable, Hashable, CaseIterable, Identifiable {
    case all
    case failed

    public var id: String { rawValue }

    public var title: String {
        switch self {
        case .all: "All requests"
        case .failed: "Failed only"
        }
    }

    /// Whether the tool is asked with `--failed`.
    public var failedOnly: Bool { self == .failed }
}

/// The text of one cell of the traffic table. A placeholder (no app, no connector, a kind of
/// request that has no tool) shows in grey.
public struct GatewayTrafficCell: Sendable, Hashable {
    public var text: String
    public var placeholder: Bool

    public init(_ text: String, placeholder: Bool = false) {
        self.text = text
        self.placeholder = placeholder
    }
}

/// The empty sheet: its title and its line.
public struct GatewayTrafficEmpty: Sendable, Hashable {
    public var title: String
    public var text: String
}

/// The traffic sheet of the Connectors page: every request that reached the address. What each
/// cell says, and why an action cannot be used.
public enum GatewayTraffic {
    /// How many requests the sheet reads.
    public static let last = 200

    public static let title = "Traffic at the Address"
    public static let help = "Every request that reached the address: which app, which tool, when and whether it worked. Chatkeep never keeps what was asked or answered, and never the key. It keeps the newest 5,000 requests"

    // MARK: - Cells

    /// `14:02:07` today, `6 Dec 14:02:07` on another day of this year, `6 Dec 2025 14:02:07`
    /// in another year. `calendar` gives the time zone and the names of the months.
    public static func time(_ date: Date?, now: Date, calendar: Calendar) -> String {
        guard let date else { return "" }
        let formatter = DateFormatter()
        formatter.calendar = calendar
        formatter.timeZone = calendar.timeZone
        formatter.locale = calendar.locale ?? Locale(identifier: "en_US_POSIX")
        if calendar.isDate(date, inSameDayAs: now) {
            formatter.dateFormat = "HH:mm:ss"
        } else if calendar.isDate(date, equalTo: now, toGranularity: .year) {
            formatter.dateFormat = "d MMM HH:mm:ss"
        } else {
            formatter.dateFormat = "d MMM yyyy HH:mm:ss"
        }
        return formatter.string(from: date)
    }

    /// The app that sent it, or grey `Unknown`.
    public static func app(_ entry: GatewayTrafficLog.Entry) -> GatewayTrafficCell {
        guard let client = entry.client, !client.isEmpty else { return GatewayTrafficCell("Unknown", placeholder: true) }
        return GatewayTrafficCell(client)
    }

    /// The connector's name, or grey `None`.
    public static func connector(_ entry: GatewayTrafficLog.Entry) -> GatewayTrafficCell {
        guard let connector = entry.connector else { return GatewayTrafficCell("None", placeholder: true) }
        return GatewayTrafficCell(connector.name)
    }

    /// For a call the tool; for the other kinds a grey word.
    public static func tool(_ entry: GatewayTrafficLog.Entry) -> GatewayTrafficCell {
        switch entry.kind.shown {
        case .call:
            guard let tool = entry.tool, !tool.isEmpty else { return GatewayTrafficCell("Unknown", placeholder: true) }
            return GatewayTrafficCell(tool)
        case .list: return GatewayTrafficCell("Tool list", placeholder: true)
        case .start: return GatewayTrafficCell("Start", placeholder: true)
        case .refused: return GatewayTrafficCell("Refused", placeholder: true)
        case .other, .unknown: return GatewayTrafficCell("Other", placeholder: true)
        }
    }

    /// A green `OK`, an orange `Refused` or a red `Failed`, with what happened in its tooltip.
    public static func result(_ entry: GatewayTrafficLog.Entry) -> GatewayChip {
        let help = sentence(entry)
        if entry.kind.shown == .refused {
            return GatewayChip("Refused", .warning, symbol: "hand.raised.fill", help: help)
        }
        if entry.ok {
            return GatewayChip("OK", .good, symbol: "checkmark", help: help)
        }
        return GatewayChip("Failed", .failure, symbol: "exclamationmark.octagon.fill", help: help)
    }

    /// What happened, in one plain sentence: the one for its reason, or else one for how it
    /// ended.
    public static func sentence(_ entry: GatewayTrafficLog.Entry) -> String {
        if let reason = entry.reason, !reason.isEmpty { return reasonSentence(reason) }
        if entry.kind.shown == .refused { return "Chatkeep refused this request." }
        if entry.ok { return "It worked." }
        if let status = entry.status { return "It did not work. The address answered with status \(status)." }
        return "It did not work."
    }

    /// The sentence for a reason word. A word this app does not know is shown as it is, with
    /// spaces for its underscores and a capital first letter.
    public static func reasonSentence(_ reason: String) -> String {
        if let known = knownReason(reason) { return known }
        let words = reason.replacingOccurrences(of: "_", with: " ").trimmingCharacters(in: .whitespaces)
        guard let first = words.first else { return "It did not work." }
        return first.uppercased() + words.dropFirst()
    }

    /// The sentence for a reason word this app knows; `nil` for any other.
    public static func knownReason(_ reason: String) -> String? {
        switch reason {
        case "wrong_key": "The app used the address with a wrong or old key."
        case "origin": "A web page tried to use the address. Chatkeep does not allow that."
        case "host": "The request was not meant for this Mac, so Chatkeep refused it."
        case "method": "The app asked in a way the address does not take."
        case "accept": "The app does not take the kind of answer the address gives."
        case "too_large": "The request was too large."
        case "protocol_version": "The app uses a version of MCP that Chatkeep does not support."
        case "invalid_json": "Chatkeep could not read what the app sent."
        case "unknown_tool": "The app asked for a tool that is not at the address."
        case "unknown_connector": "The app asked for a connector that is not in Chatkeep."
        case "unreachable": "The service did not answer."
        case "bad_answer": "The service answered with an error."
        case "sign_in_needed": "The connector has to sign in again."
        case "sign_in_refused": "The service refused the sign-in."
        case "sign_in_failed": "Signing in to the service did not work."
        case "sign_in_timeout": "The sign-in took too long."
        case "key_refused": "The service did not accept the key Chatkeep has for it."
        case "keychain_unavailable": "The Keychain refused to give Chatkeep the sign-in."
        default: nil
        }
    }

    /// `412 ms`, `1,234 ms`, and from 10,000 ms in seconds: `12.3 s`. Empty when the log does not
    /// say.
    public static func duration(_ milliseconds: Int?) -> String {
        guard let milliseconds, milliseconds >= 0 else { return "" }
        guard milliseconds >= 10_000 else { return "\(grouped(milliseconds)) ms" }
        let tenths = (milliseconds + 50) / 100
        return "\(grouped(tenths / 10)).\(tenths % 10) s"
    }

    /// `12,345`: thousands apart with a comma, as in the rest of the app's English.
    static func grouped(_ number: Int) -> String {
        let digits = String(number)
        var result = ""
        for (index, digit) in digits.enumerated() {
            if index > 0, (digits.count - index) % 3 == 0 { result.append(",") }
            result.append(digit)
        }
        return result
    }

    // MARK: - Around the table

    /// `Showing 50 of 123`, or `Showing all 12` when every one is shown; `nil` for an empty log.
    /// `total` is the whole log, also when a filter leaves requests out, so Failed Only says
    /// `Showing 5 failed of 123`.
    public static func count(_ log: GatewayTrafficLog, filter: GatewayTrafficFilter = .all) -> String? {
        guard log.total > 0 else { return nil }
        let shown = min(log.shown, log.total)
        if filter == .failed { return "Showing \(grouped(shown)) failed of \(grouped(log.total))" }
        return shown == log.total ? "Showing all \(grouped(log.total))" : "Showing \(grouped(shown)) of \(grouped(log.total))"
    }

    /// What the sheet says when there is nothing to show. `wholeTotal` is how many requests the
    /// whole log holds, when known: with none at all, the failed filter says so too.
    public static func empty(_ filter: GatewayTrafficFilter, wholeTotal: Int?) -> GatewayTrafficEmpty {
        if filter == .failed, wholeTotal != 0 {
            return GatewayTrafficEmpty(title: "No Failed Requests", text: "Every request in the log worked.")
        }
        return GatewayTrafficEmpty(title: "No Requests Yet", text: "Nothing has used the address yet.")
    }

    // MARK: - Actions

    static let readingLog = "Chatkeep is still reading the log."
    static let emptyAlready = "The log is empty already."

    /// Why Clear Log cannot be used. `wholeTotal` is how many requests the whole log holds;
    /// `nil` while that is not read.
    public static func clearProblem(wholeTotal: Int?) -> String? {
        guard let wholeTotal else { return readingLog }
        return wholeTotal == 0 ? emptyAlready : nil
    }

    /// Why Refresh cannot be used.
    public static func refreshProblem(isLoading: Bool) -> String? {
        isLoading ? readingLog : nil
    }

    public static let clearTitle = "Clear the Traffic Log?"

    /// `All 123 requests are removed. No backup is kept.`
    public static func clearText(total: Int) -> String {
        let requests = total == 1 ? "The one request is removed." : "All \(grouped(total)) requests are removed."
        return "\(requests) No backup is kept."
    }
}
