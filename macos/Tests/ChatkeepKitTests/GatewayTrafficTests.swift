@testable import ChatkeepKit
import Foundation
import Testing

/// `claude gateway log`: the log decoded, the argv of its commands, and what each cell of the
/// traffic sheet says.
struct GatewayTrafficTests {
    private func log() throws -> GatewayTrafficLog {
        try #require(try Fixture.decode("claude-gateway-log", as: GatewayTrafficLog.self).data)
    }

    private func entry(_ index: Int) throws -> GatewayTrafficLog.Entry {
        let entries = try log().entries
        try #require(entries.indices.contains(index))
        return entries[index]
    }

    private func at(_ text: String) -> Date {
        ISO8601DateFormatter().date(from: text)!
    }

    private var amsterdam: Calendar {
        var calendar = Calendar(identifier: .gregorian)
        calendar.timeZone = TimeZone(identifier: "Europe/Amsterdam")!
        calendar.locale = Locale(identifier: "en_US_POSIX")
        return calendar
    }

    // MARK: - Decoding

    @Test func theLogDecodes() throws {
        let response = try Fixture.decode("claude-gateway-log", as: GatewayTrafficLog.self)
        #expect(response.command == "claude gateway log")
        let log = try #require(response.data)
        #expect(log.path == "/Users/me/.chatkeep/gateway/traffic.jsonl")
        #expect(log.total == 123 && log.shown == 8)
        // The last row has no `ok`: it is skipped, not the whole log.
        #expect(log.entries.count == 7)
        let first = try #require(log.entries.first)
        #expect(first.at == at("2026-12-07T20:15:03Z"))
        #expect(first.kind == .call && first.ok && first.reason == nil)
        #expect(first.client == "claude-code 2.1.0")
        #expect(first.connector == GatewayTrafficLog.Entry.Connector(key: "sentry", name: "Sentry"))
        #expect(first.tool == "search_issues" && first.durationMs == 412 && first.status == 200)
        #expect(log.entries.map(\.kind) == [.call, .call, .list, .start, .refused, .other, .unknown("ping")])
        let refused = log.entries[4]
        #expect(refused.client == nil && refused.connector == nil && refused.tool == nil)
        #expect(!refused.ok && refused.reason == "wrong_key" && refused.status == 401)
    }

    @Test func anUnknownKindIsShownAsOther() throws {
        let ping = try entry(6)
        #expect(ping.kind == .unknown("ping") && !ping.kind.isKnown)
        #expect(ping.kind.shown == .other)
        #expect(GatewayTrafficLog.Entry.Kind.call.shown == .call)
        #expect(GatewayTraffic.tool(ping) == GatewayTrafficCell("Other", placeholder: true))
    }

    @Test func anEmptyLogDecodes() throws {
        let log = try #require(try Fixture.decode("claude-gateway-log-empty", as: GatewayTrafficLog.self).data)
        #expect(log.total == 0 && log.shown == 0 && log.entries.isEmpty)
        #expect(GatewayTraffic.count(log) == nil)
    }

    @Test func aMissingShownCountsTheEntries() throws {
        let json = """
        {"ok": true, "command": "claude gateway log", "dry_run": false, "results": [{"tool": "claude", "data": {
          "path": "/x", "total": 4, "entries": [{"kind": "list", "ok": true}]
        }}]}
        """
        let log = try #require(try EnvelopeDecoder.decode(Data(json.utf8), as: GatewayTrafficLog.self).data)
        #expect(log.shown == 1 && log.entries.first?.at == nil && log.entries.first?.durationMs == nil)
    }

    // MARK: - Commands

    @Test func theCommands() {
        let read = CLI.gatewayLog(last: 200)
        #expect(read.argv == ["--json", "claude", "gateway", "log", "--last=200"])
        #expect(!read.changesData && read.stoppable)
        #expect(CLI.gatewayLog(last: 200, failedOnly: true).argv == ["--json", "claude", "gateway", "log", "--last=200", "--failed"])
        #expect(CLI.gatewayLog(last: 50, connector: "-sentry", failedOnly: true).argv
            == ["--json", "claude", "gateway", "log", "--last=50", "--connector=-sentry", "--failed"])
        #expect(CLI.gatewayLog(last: 0).argv == ["--json", "claude", "gateway", "log", "--last=1"])
        let clear = CLI.clearGatewayLog()
        #expect(clear.command(.apply).argv == ["--json", "claude", "gateway", "log", "clear", "-y"])
        #expect(clear.command(.preview).argv == ["--json", "claude", "gateway", "log", "clear", "-n"])
        #expect(clear.command(.apply).changesData && !clear.command(.apply).stoppable)
    }

    // MARK: - Cells

    @Test func theTime() {
        let now = at("2026-12-07T21:00:00Z")
        let calendar = amsterdam
        #expect(GatewayTraffic.time(at("2026-12-07T13:02:07Z"), now: now, calendar: calendar) == "14:02:07")
        #expect(GatewayTraffic.time(at("2026-12-06T08:01:02Z"), now: now, calendar: calendar) == "6 Dec 09:01:02")
        #expect(GatewayTraffic.time(at("2025-12-31T22:59:59Z"), now: now, calendar: calendar) == "31 Dec 2025 23:59:59")
        // Just after midnight in Amsterdam is another day there, though the same day in UTC.
        #expect(GatewayTraffic.time(at("2026-12-07T23:30:00Z"), now: now, calendar: calendar) == "8 Dec 00:30:00")
        #expect(GatewayTraffic.time(nil, now: now, calendar: calendar) == "")
    }

    @Test func theAppConnectorAndToolCells() throws {
        let call = try entry(0)
        #expect(GatewayTraffic.app(call) == GatewayTrafficCell("claude-code 2.1.0"))
        #expect(GatewayTraffic.connector(call) == GatewayTrafficCell("Sentry"))
        #expect(GatewayTraffic.tool(call) == GatewayTrafficCell("search_issues"))

        let refused = try entry(4)
        #expect(GatewayTraffic.app(refused) == GatewayTrafficCell("Unknown", placeholder: true))
        #expect(GatewayTraffic.connector(refused) == GatewayTrafficCell("None", placeholder: true))
        #expect(GatewayTraffic.tool(refused) == GatewayTrafficCell("Refused", placeholder: true))
        #expect(GatewayTraffic.tool(try entry(2)) == GatewayTrafficCell("Tool list", placeholder: true))
        #expect(GatewayTraffic.tool(try entry(3)) == GatewayTrafficCell("Start", placeholder: true))
        #expect(GatewayTraffic.tool(try entry(5)) == GatewayTrafficCell("Other", placeholder: true))

        let nameless = GatewayTrafficLog.Entry(at: nil, kind: .call, client: "", ok: true)
        #expect(GatewayTraffic.tool(nameless) == GatewayTrafficCell("Unknown", placeholder: true))
        #expect(GatewayTraffic.app(nameless) == GatewayTrafficCell("Unknown", placeholder: true))
    }

    @Test func theResultChip() throws {
        #expect(GatewayTraffic.result(try entry(0)) == GatewayChip("OK", .good, symbol: "checkmark", help: "It worked."))
        #expect(GatewayTraffic.result(try entry(1))
            == GatewayChip("Failed", .failure, symbol: "exclamationmark.octagon.fill", help: "The connector has to sign in again."))
        #expect(GatewayTraffic.result(try entry(4))
            == GatewayChip("Refused", .warning, symbol: "hand.raised.fill", help: "The app used the address with a wrong or old key."))
        #expect(GatewayTraffic.result(try entry(5)).help == "Rate limited")
        let bare = GatewayTrafficLog.Entry(at: nil, kind: .refused, ok: false)
        #expect(GatewayTraffic.result(bare).help == "Chatkeep refused this request.")
        let status = GatewayTrafficLog.Entry(at: nil, kind: .call, ok: false, status: 502)
        #expect(GatewayTraffic.result(status).text == "Failed")
        #expect(GatewayTraffic.result(status).help == "It did not work. The address answered with status 502.")
        #expect(GatewayTraffic.sentence(GatewayTrafficLog.Entry(at: nil, kind: .call, ok: false)) == "It did not work.")
    }

    @Test func theReasonSentences() {
        let known = [
            "wrong_key", "origin", "host", "method", "accept", "too_large", "protocol_version", "invalid_json",
            "unknown_tool", "unknown_connector", "unreachable", "bad_answer", "sign_in_needed",
            "sign_in_refused", "sign_in_failed", "sign_in_timeout", "key_refused", "keychain_unavailable",
        ]
        for reason in known {
            let sentence = GatewayTraffic.knownReason(reason)
            #expect(sentence != nil, "\(reason) has a sentence")
            #expect(sentence?.hasSuffix(".") == true)
            #expect(sentence.map { !$0.contains("_") } == true)
        }
        #expect(Set(known.compactMap(GatewayTraffic.knownReason)).count == known.count)
        #expect(GatewayTraffic.reasonSentence("origin") == "A web page tried to use the address. Chatkeep does not allow that.")
        #expect(GatewayTraffic.knownReason("rate_limited") == nil)
        #expect(GatewayTraffic.reasonSentence("rate_limited") == "Rate limited")
        #expect(GatewayTraffic.reasonSentence("x") == "X")
        #expect(GatewayTraffic.reasonSentence("_") == "It did not work.")
    }

    @Test func theDuration() {
        #expect(GatewayTraffic.duration(412) == "412 ms")
        #expect(GatewayTraffic.duration(0) == "0 ms")
        #expect(GatewayTraffic.duration(1234) == "1,234 ms")
        #expect(GatewayTraffic.duration(9999) == "9,999 ms")
        #expect(GatewayTraffic.duration(10_000) == "10.0 s")
        #expect(GatewayTraffic.duration(12_345) == "12.3 s")
        #expect(GatewayTraffic.duration(12_350) == "12.4 s")
        #expect(GatewayTraffic.duration(1_234_567) == "1,234.6 s")
        #expect(GatewayTraffic.duration(nil) == "")
        #expect(GatewayTraffic.duration(-1) == "")
    }

    // MARK: - Around the table

    @Test func theCount() throws {
        #expect(GatewayTraffic.count(try log()) == "Showing 8 of 123")
        #expect(GatewayTraffic.count(GatewayTrafficLog(path: "/x", total: 12, shown: 12, entries: [])) == "Showing all 12")
        #expect(GatewayTraffic.count(GatewayTrafficLog(path: "/x", total: 4_321, shown: 200, entries: [])) == "Showing 200 of 4,321")
        // The total is the whole log, also with a filter.
        #expect(GatewayTraffic.count(GatewayTrafficLog(path: "/x", total: 123, shown: 5, entries: []), filter: .failed) == "Showing 5 failed of 123")
        #expect(GatewayTraffic.count(GatewayTrafficLog(path: "/x", total: 0, shown: 0, entries: []), filter: .failed) == nil)
    }

    @Test func theEmptyState() {
        let none = GatewayTrafficEmpty(title: "No Requests Yet", text: "Nothing has used the address yet.")
        #expect(GatewayTraffic.empty(.all, wholeTotal: 0) == none)
        #expect(GatewayTraffic.empty(.all, wholeTotal: nil) == none)
        #expect(GatewayTraffic.empty(.failed, wholeTotal: 0) == none)
        #expect(GatewayTraffic.empty(.failed, wholeTotal: 12).title == "No Failed Requests")
        #expect(GatewayTraffic.empty(.failed, wholeTotal: nil).title == "No Failed Requests")
    }

    @Test func theFilter() {
        #expect(GatewayTrafficFilter.allCases.map(\.title) == ["All requests", "Failed only"])
        #expect(!GatewayTrafficFilter.all.failedOnly && GatewayTrafficFilter.failed.failedOnly)
    }

    @Test func theButtons() {
        #expect(GatewayTraffic.clearProblem(wholeTotal: nil) == "Chatkeep is still reading the log.")
        #expect(GatewayTraffic.clearProblem(wholeTotal: 0) == "The log is empty already.")
        #expect(GatewayTraffic.clearProblem(wholeTotal: 3) == nil)
        #expect(GatewayTraffic.refreshProblem(isLoading: true) == "Chatkeep is still reading the log.")
        #expect(GatewayTraffic.refreshProblem(isLoading: false) == nil)
        #expect(GatewayTraffic.clearTitle == "Clear the Traffic Log?")
        #expect(GatewayTraffic.clearText(total: 123) == "All 123 requests are removed. No backup is kept.")
        #expect(GatewayTraffic.clearText(total: 1) == "The one request is removed. No backup is kept.")
    }

    @Test func trafficOpensUnlessTheAddressIsStillBeingRead() {
        let off = GatewayAddressState(
            settingsPath: "/x",
            address: nil,
            service: GatewayService(available: true, installed: false, running: false, thisVersion: "1.8.0"),
            claudeCodeCommand: nil
        )
        #expect(GatewayAddressPart.trafficProblem(nil, isReading: true) == "Chatkeep is still reading the address.")
        #expect(GatewayAddressPart.trafficProblem(nil, isReading: false) == nil)
        #expect(GatewayAddressPart.trafficProblem(off, isReading: true) == nil)
        #expect(GatewayAddressPart.trafficProblem(off, isReading: false) == nil)
    }

    @Test func theTextsHaveNoTypographicDashes() {
        let texts = [GatewayTraffic.title, GatewayTraffic.help, GatewayTraffic.clearTitle, GatewayTraffic.clearText(total: 5)]
            + ["wrong_key", "origin", "host", "method", "too_large", "protocol_version", "invalid_json"].compactMap(GatewayTraffic.knownReason)
        for text in texts {
            #expect(!text.contains("\u{2014}") && !text.contains("\u{2013}"))
        }
    }
}
