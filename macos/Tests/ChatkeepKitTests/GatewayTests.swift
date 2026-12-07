@testable import ChatkeepKit
import Foundation
import Testing

/// `claude gateway`: the examples of docs/json.md and real output decoded, the argv of every
/// command, and what the Connectors page and To Do in Claude work out from the lists.
struct GatewayTests {
    private let work = "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b"
    private let home = "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d"
    private let spare = "c051b75b-a5b7-4612-b2d0-f33553cc774f/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d"

    private func label(_ member: String) -> String {
        [work: "Work", home: "Studio", spare: "Client A"][member] ?? member
    }

    private func several() throws -> GatewayList {
        try #require(try Fixture.decode("claude-gateway-ls-several", as: GatewayList.self).data)
    }

    private func connector(_ key: String) throws -> GatewayConnector {
        try #require(try several().connectors.first { $0.key == key })
    }

    private func at(_ text: String) -> Date? {
        ISO8601DateFormatter().date(from: text)
    }

    // MARK: - Decoding

    @Test func theExampleOfTheContract() throws {
        let response = try Fixture.decode("claude-gateway-ls", as: GatewayList.self)
        #expect(response.command == "claude gateway ls")
        let list = try #require(response.data)
        #expect(list.storePath == "/Users/me/.chatkeep/gateway/connectors.json")
        #expect(list.keychain)
        let linear = try #require(list.connectors.first)
        #expect(linear.key == "linear" && linear.prefix == "linear")
        #expect(linear.auth == .oauth && linear.state == .ready && linear.listed)
        #expect(linear.toolsTotal == 2 && linear.toolsEnabled == 1)
        #expect(linear.toolsReadAt == at("2026-12-07T09:40:02Z"))
        #expect(linear.tools.map(\.exposedName) == ["linear__list_issues", "linear__delete_issue"])
        #expect(linear.tools[1].description == "Delete an issue" && !linear.tools[1].enabled)
        #expect(linear.signIn?.scopes == ["read", "write"])
        #expect(linear.alsoInClaude == [.init(member: "aaaaaaaa-.../org-a", label: "Work", name: "Linear")])
        #expect(linear.lastError == nil)
    }

    @Test func severalConnectorsAndTheirStates() throws {
        let list = try several()
        #expect(list.connectors.map(\.key) == ["cloudflare_api", "sentry", "linear", "internal_tracker", "docs", "plane"])
        let cloudflare = list.connectors[0]
        #expect(cloudflare.urlMasked && cloudflare.urlShown == "https://mcp.cloudflare.example/mcp?...")
        #expect(cloudflare.url == "https://mcp.cloudflare.example/mcp?token=abc")
        #expect(list.connectors[1].lastError == .init(at: at("2026-12-07T14:02:00Z"), message: "Sentry does not answer."))
        #expect(list.connectors[2].state == .signInAgain)
        #expect(list.connectors[3].auth == .key && list.connectors[3].toolsReadAt == nil)
        #expect(list.connectors[4].auth == GatewayAuth.none)
        #expect(!list.connectors[5].enabled && !list.connectors[5].listed)
    }

    @Test func aNewerToolsWordsStayReadable() throws {
        let document = Data(#"""
        {"ok": true, "command": "claude gateway ls", "dry_run": false, "results": [{"tool": "claude", "data": {
          "store_path": "/s", "keychain": false,
          "connectors": [{"key": "k", "name": "K", "url": "https://k.test", "url_shown": "https://k.test", "url_masked": false,
            "prefix": "k", "auth": "passkey", "state": "paused", "enabled": true, "listed": false, "added_at": null,
            "tools_total": 0, "tools_enabled": 0, "tools_read_at": null, "tools": [], "last_error": null, "sign_in": null,
            "also_in_claude": []}]}}]}
        """#.utf8)
        let list = try #require(try EnvelopeDecoder.decode(document, as: GatewayList.self).data)
        #expect(list.connectors[0].auth == .unknown("passkey"))
        #expect(list.connectors[0].state == .unknown("paused"))
    }

    @Test func refreshAndWrites() throws {
        let refresh = try #require(try Fixture.decode("claude-gateway-refresh", as: GatewayRefresh.self).data)
        #expect(refresh.connectors.map(\.key) == ["cloudflare_api", "docs", "sentry"])
        #expect(refresh.connectors[2] == .init(key: "sentry", name: "Sentry", ok: false, error: "Sentry does not answer.", reason: "unreachable"))
        #expect(refresh.connectors[0].toolsTotal == 14)

        // Real output: an address with a secret is shown without it, and the add says what is next.
        let add = try Fixture.decode("claude-gateway-add", as: GatewayReport.self)
        #expect(add.command == "claude gateway add" && !add.dryRun)
        let added = try #require(add.data)
        #expect(added.report.title == "Gateway add")
        #expect(added.connector?.state == .signedOut && added.connector?.auth == .oauth)
        #expect(added.report.applied.first?.contains("token=abc") == false)
        #expect(added.nextStep?.hasPrefix("Sign in") == true)
        #expect(added.authorization == nil)

        let signIn = try #require(try Fixture.decode("claude-gateway-sign-in", as: GatewayReport.self).data)
        #expect(signIn.authorization?.renewable == true)
        #expect(signIn.authorization?.reusedRegistration == false)
        #expect(signIn.connector?.state == .ready)
    }

    @Test func removeGivesNoConnector() throws {
        let document = Data(#"""
        {"ok": true, "command": "claude gateway remove", "dry_run": false, "results": [{"tool": "claude", "data": {
          "title": "Gateway remove", "warnings": [], "skipped": [], "applied": ["remove Docs"], "rewritten_keys": [],
          "connector": null}}]}
        """#.utf8)
        let removed = try #require(try EnvelopeDecoder.decode(document, as: GatewayReport.self).data)
        #expect(removed.connector == nil && removed.report.applied == ["remove Docs"])
    }

    @Test func refusalsByTheirReason() {
        let refused = { (reason: String) in
            ChatkeepError(kind: .failed, message: "m", reason: reason)
        }
        #expect(GatewayRefusal(refused("duplicate_address")) == .duplicateAddress)
        #expect(GatewayRefusal(refused("no_sign_in")) == .noSignIn)
        #expect(GatewayRefusal(refused("keychain_unavailable")) == .keychainUnavailable)
        #expect(GatewayRefusal(refused("sign_in_timeout")) == .signInTimeout)
        #expect(GatewayRefusal(refused("something_new")) == .other)
        // Only a refusal of kind `failed` carries a reason.
        #expect(GatewayRefusal(ChatkeepError(kind: .usage, message: "m", reason: "bad_key")) == .other)
        #expect(GatewayRefusal(reason: "unreachable") == .unreachable)
        #expect(GatewayRefusal(reason: nil) == .other)
    }

    // MARK: - Commands

    @Test func commands() {
        #expect(CLI.gateway().argv == ["--json", "claude", "gateway", "ls"])
        #expect(!CLI.gateway().changesData && CLI.gateway().stoppable)
        #expect(CLI.refreshGateway().argv == ["--json", "claude", "gateway", "refresh"])
        #expect(CLI.refreshGateway("-odd").argv == ["--json", "claude", "gateway", "refresh", "--", "-odd"])
        // The lists it writes are never left half written.
        #expect(!CLI.refreshGateway().stoppable)

        #expect(CLI.addGatewayConnector(name: "-Sentry", url: "https://mcp.sentry.dev/mcp").command(.apply).argv
            == ["--json", "claude", "gateway", "add", "-y", "--name=-Sentry", "--url=https://mcp.sentry.dev/mcp"])
        #expect(CLI.addGatewayConnector(name: "T", url: "https://t.test", auth: .key).command(.preview).argv
            == ["--json", "claude", "gateway", "add", "-n", "--name=T", "--url=https://t.test", "--auth=key"])
        #expect(CLI.renameGatewayConnector("cloudflare_api", to: "Cloudflare").command(.apply).argv
            == ["--json", "claude", "gateway", "rename", "-y", "--name=Cloudflare", "--", "cloudflare_api"])
        #expect(CLI.removeGatewayConnector("docs").command(.apply).argv == ["--json", "claude", "gateway", "remove", "-y", "--", "docs"])
        #expect(CLI.switchGatewayConnector("docs", on: true).command(.apply).argv == ["--json", "claude", "gateway", "on", "-y", "--", "docs"])
        #expect(CLI.switchGatewayConnector("docs", on: false).command(.apply).argv == ["--json", "claude", "gateway", "off", "-y", "--", "docs"])
        #expect(CLI.signOutGateway("linear").command(.apply).argv == ["--json", "claude", "gateway", "sign-out", "-y", "--", "linear"])

        #expect(CLI.chooseGatewayTools("linear", only: ["a", "-b"]).command(.apply).argv
            == ["--json", "claude", "gateway", "tools", "-y", "--only=a", "--only=-b", "--", "linear"])
        #expect(CLI.chooseGatewayTools("linear", only: []).command(.apply).argv
            == ["--json", "claude", "gateway", "tools", "-y", "--only", "--", "linear"])
        #expect(CLI.chooseGatewayTools("linear", only: nil).command(.apply).argv
            == ["--json", "claude", "gateway", "tools", "-y", "--all", "--", "linear"])
    }

    @Test func aSignInCanBeStoppedAndAKeyNeverStandsInTheArguments() {
        let signIn = CLI.signInGateway("linear")
        #expect(signIn.command(.apply).argv == ["--json", "claude", "gateway", "sign-in", "-y", "--wait=420", "--", "linear"])
        #expect(signIn.command(.apply).changesData && signIn.command(.apply).stoppable)
        // Every other write runs to its end.
        #expect(!CLI.signOutGateway("linear").command(.apply).stoppable)
        #expect(!CLI.move(.project(from: "/a", to: "/b")).command(.apply).stoppable)
        #expect(CLI.move(.project(from: "/a", to: "/b")).command(.preview).stoppable)

        #expect(CLI.setGatewayKey("tracker").command(.apply).argv == ["--json", "claude", "gateway", "set-key", "-y", "--", "tracker"])
        #expect(GatewayKeyFailure.input("  sk-123\n") == Data("sk-123".utf8))
        #expect(GatewayKeyFailure.input(" \n") == nil)
        #expect(GatewaySignInWait.words == "7 minutes")
    }

    // MARK: - The page

    @Test func troubleComesFromTheStateAndTheLastRefresh() throws {
        let sentry = try connector("sentry")
        let unreachable = GatewayRefresh.Entry(key: "sentry", name: "Sentry", ok: false, error: "Sentry does not answer.", reason: "unreachable")
        #expect(GatewayTrouble.of(sentry, refreshed: unreachable) == .notAnswering(since: at("2026-12-07T14:02:00Z")))
        // Without a refresh of this run the tool's own sentence shows.
        #expect(GatewayTrouble.of(sentry, refreshed: nil) == .failing("Sentry does not answer."))
        // The listing itself says why, so the page knows without a refresh of its own.
        var told = sentry
        told.lastError?.reason = "unreachable"
        #expect(GatewayTrouble.of(told, refreshed: nil) == .notAnswering(since: at("2026-12-07T14:02:00Z")))
        // A connector with a key that lost it has no sign-in to renew: it needs its key again.
        var keyless = told
        keyless.auth = .key
        keyless.lastError?.reason = "sign_in_needed"
        #expect(GatewayTrouble.of(keyless, refreshed: nil) == .noKey)
        #expect(ConnectorCells.signIn(.gateway(keyless), trouble: .noKey) == .chip(GatewayChip("No key", .warning, symbol: "exclamationmark.triangle.fill", help: "Chatkeep has no key for Sentry any more.")))
        var keychain = unreachable
        keychain.reason = "keychain_unavailable"
        #expect(GatewayTrouble.of(sentry, refreshed: keychain) == .keychain)
        keychain.reason = "key_refused"
        #expect(GatewayTrouble.of(sentry, refreshed: keychain) == .keyRefused)

        // A good refresh or sign-in clears the error; an old answer then says nothing.
        var fine = sentry
        fine.lastError = nil
        #expect(GatewayTrouble.of(fine, refreshed: unreachable) == nil)
        #expect(GatewayTrouble.of(try connector("linear"), refreshed: nil) == .signInRanOut)
        #expect(GatewayTrouble.keychain.stopsTheTools && !GatewayTrouble.notAnswering(since: nil).stopsTheTools)
    }

    @Test func rowsKeepTheGatewayFirstAndLeaveOutWhatGoesThroughIt() throws {
        let claude = try #require(try Fixture.decode("claude-connectors-ls", as: ConnectorList.self).data)
        let rows = ConnectorRow.rows(gateway: try several(), claude: claude)
        // Plane goes through the gateway: the tool named the accounts that connect it in Claude.
        // Local servers (Books, notes) are not connectors of an account.
        #expect(rows.map(\.name) == ["Cloudflare API", "Sentry", "Linear", "Internal tracker", "Docs", "Plane", "Hooks", "Staff MCP", "Tracker", "Claude Docs"])
        #expect(rows[0].id == "gateway:cloudflare_api" && rows[6].id.hasPrefix("claude:"))
        #expect(rows.filter { $0.gateway != nil }.count == 6)

        // An address as shown counts too, a closing slash and the case of the host aside.
        var list = try several()
        list.connectors[0].urlShown = "https://STAFF-mcp.example.com/mcp/"
        #expect(!ConnectorRow.rows(gateway: list, claude: claude).map(\.name).contains("Staff MCP"))
        #expect(ConnectorRow.rows(gateway: nil, claude: nil).isEmpty)
    }

    @Test func theCellsOfEachKindOfRow() throws {
        let claude = try #require(try Fixture.decode("claude-connectors-ls", as: ConnectorList.self).data)
        let row = { (key: String) in ConnectorRow.gateway(try self.connector(key)) }

        #expect(ConnectorCells.signIn(try row("cloudflare_api"), trouble: nil) == .chip(GatewayChip("Signed in", .good, symbol: "checkmark", help: "Its sign-in is in the Keychain of this Mac.")))
        #expect(ConnectorCells.signIn(try row("linear"), trouble: .signInRanOut) == .chip(GatewayChip("Sign in again", .warning, symbol: "exclamationmark.triangle.fill", help: "Its sign-in ran out and could not be renewed.")))
        #expect(ConnectorCells.signIn(try row("internal_tracker"), trouble: nil) == .button("Add Key…"))
        if case .chip(let chip) = ConnectorCells.signIn(try row("docs"), trouble: nil) { #expect(chip.text == "Not needed" && chip.tone == .plain) } else { Issue.record("a chip") }
        if case .chip(let chip) = ConnectorCells.signIn(try row("sentry"), trouble: .keychain) { #expect(chip.text == "Unknown") } else { Issue.record("a chip") }
        var tracker = try connector("internal_tracker")
        tracker.state = .ready
        if case .chip(let chip) = ConnectorCells.signIn(.gateway(tracker), trouble: nil) { #expect(chip.text == "Key saved" && chip.tone == .good) } else { Issue.record("a chip") }
        var signedOut = try connector("linear")
        signedOut.state = .signedOut
        #expect(ConnectorCells.signIn(.gateway(signedOut), trouble: nil) == .button("Sign In…"))

        #expect(ConnectorCells.tools(try row("cloudflare_api")).text == "12 of 14 on")
        #expect(ConnectorCells.tools(try row("docs")).text == "All 2 on")
        #expect(ConnectorCells.tools(try row("linear")).text == "1 on")
        #expect(ConnectorCells.tools(try row("internal_tracker")).text == "Sign in to see them")

        #expect(ConnectorCells.handedOn(try row("linear"), trouble: .signInRanOut, address: .on).tone == .warning)
        #expect(ConnectorCells.handedOn(try row("linear"), trouble: .signInRanOut, address: .on).text == "Stopped")
        #expect(ConnectorCells.handedOn(try row("sentry"), trouble: .keychain, address: .on).text == "Stopped")
        let silent = ConnectorCells.handedOn(try row("sentry"), trouble: .notAnswering(since: nil), address: .on)
        #expect(silent.text == "Does not answer" && silent.tone == .failure)

        let docs = try #require(claude.connectors.first { $0.builtIn })
        let anthropic = ConnectorRow.inClaude(docs)
        #expect(ConnectorCells.signIn(anthropic, trouble: nil) == .chip(GatewayChip("With the account", .plain, help: "Anthropic runs it. It is connected with the account, in Claude.")))
        #expect(ConnectorCells.tools(anthropic).text == "Of Anthropic")
        #expect(ConnectorCells.handedOn(anthropic, trouble: nil, address: .on).text == "Per account, in Claude")
        let staff = ConnectorRow.inClaude(try #require(claude.connectors.first { $0.name == "Staff MCP" }))
        #expect(ConnectorCells.handedOn(staff, trouble: nil, address: .on).text == "Per account, in Claude")
        // Whatever the address does, a connector of accounts is theirs.
        #expect(ConnectorCells.handedOn(staff, trouble: nil, address: .off).text == "Per account, in Claude")
    }

    @Test func theHandedOnColumnFollowsTheAddress() throws {
        let row = { (key: String) in ConnectorRow.gateway(try self.connector(key)) }
        let cloudflare = try row("cloudflare_api")

        // Usable, and the address is on and answers: green.
        #expect(ConnectorCells.handedOn(cloudflare, trouble: nil, address: .on)
            == GatewayChip("At the address", .good, symbol: "checkmark", help: "Apps that use the address get its tools."))
        // A connector that needs no sign-in is usable too.
        #expect(ConnectorCells.handedOn(try row("docs"), trouble: nil, address: .on).text == "At the address")

        // The address is off, or not read yet: plain grey words.
        #expect(ConnectorCells.handedOn(cloudflare, trouble: nil, address: .off)
            == GatewayChip("Address off", .plain, help: "Turn on the address first. Until then no app gets its tools."))
        // On, but nothing answers there.
        let silent = ConnectorCells.handedOn(cloudflare, trouble: nil, address: .notAnswering)
        #expect(silent.text == "Address not answering" && silent.tone == .failure)

        // Switched off and not signed in say so first, whatever the address does.
        #expect(ConnectorCells.handedOn(try row("plane"), trouble: nil, address: .on)
            == GatewayChip("Switched off", .plain, help: "None of its tools are handed on. Its sign-in is kept."))
        #expect(ConnectorCells.handedOn(try row("plane"), trouble: nil, address: .off).text == "Switched off")
        #expect(ConnectorCells.handedOn(try row("internal_tracker"), trouble: nil, address: .on)
            == GatewayChip("Not yet", .plain, help: "Give Chatkeep its key first."))
        #expect(ConnectorCells.handedOn(try row("internal_tracker"), trouble: nil, address: .off).text == "Not yet")

        // A connector in trouble shows its trouble once the address is on, and the address while it is off.
        #expect(ConnectorCells.handedOn(try row("linear"), trouble: .signInRanOut, address: .on)
            == GatewayChip("Stopped", .warning, symbol: "exclamationmark.triangle.fill", help: "Apps that use the address get a clear message instead of its tools until you sign in again."))
        #expect(ConnectorCells.handedOn(try row("linear"), trouble: .signInRanOut, address: .off).text == "Address off")
        #expect(ConnectorCells.handedOn(cloudflare, trouble: .failing("Boom."), address: .on)
            == GatewayChip("Gives an error", .failure, symbol: "exclamationmark.octagon.fill", help: "Boom."))

        // No chip of the column names the Claude app.
        let chips = [GatewayAddressPart.Status.on, .off, .notAnswering].flatMap { address in
            [nil, GatewayTrouble.signInRanOut, .keychain, .notAnswering(since: nil)].map { ConnectorCells.handedOn(cloudflare, trouble: $0, address: address) }
        }
        #expect(!chips.contains { ($0.text + ($0.help ?? "")).contains("Claude app") })
    }

    @Test func theStripUnderTheTable() throws {
        let time = { (_: Date) in "14:02" }
        let cloudflare = ConnectorRow.gateway(try connector("cloudflare_api"))
        let chips = ConnectorCells.strip(cloudflare, trouble: nil, renewable: true, label: label, time: time)
        #expect(chips.map(\.text) == ["Signed in", "The sign-in renews by itself", "12 of 14 tools on", "Tools start with cloudflare_api__"])
        #expect(chips.last?.help == "At the address its tools are called cloudflare_api__ and their own name.")
        // Without a sign-in in this run it does not say whether it renews.
        #expect(ConnectorCells.strip(cloudflare, trouble: nil, renewable: nil, label: label, time: time).map(\.text)
            == ["Signed in", "12 of 14 tools on", "Tools start with cloudflare_api__"])

        let sentry = ConnectorRow.gateway(try connector("sentry"))
        let silent = ConnectorCells.strip(sentry, trouble: .notAnswering(since: at("2026-12-07T14:02:00Z")), renewable: nil, label: label, time: time)
        #expect(silent.last == GatewayChip("No answer since 14:02", .failure, symbol: "exclamationmark.octagon.fill"))
        let linear = ConnectorRow.gateway(try connector("linear"))
        #expect(ConnectorCells.strip(linear, trouble: .signInRanOut, renewable: nil, label: label, time: time).map(\.text)
            == ["Sign in again", "1 tool on", "Tools start with linear__", "The sign-in ran out"])
        let plane = ConnectorRow.gateway(try connector("plane"))
        #expect(ConnectorCells.strip(plane, trouble: nil, renewable: nil, label: label, time: time).map(\.text).last == "Switched off")

        let claude = try #require(try Fixture.decode("claude-connectors-ls", as: ConnectorList.self).data)
        let docs = ConnectorRow.inClaude(try #require(claude.connectors.first { $0.builtIn }))
        #expect(ConnectorCells.strip(docs, trouble: nil, renewable: nil, label: label, time: time).map(\.text)
            == ["Of Anthropic: it has no address Chatkeep can sign in to", "Connect it per account, in Claude"])
        let plain = ConnectorRow.inClaude(try #require(claude.connectors.first { $0.name == "Staff MCP" }))
        #expect(ConnectorCells.strip(plain, trouble: nil, renewable: nil, label: label, time: time).map(\.text)
            == ["In Work", "Add it to Chatkeep to hand it on at the address"])
    }

    @Test func noticesMostUrgentFirst() throws {
        let list = try several()
        let troubles: [String: GatewayTrouble] = ["sentry": .notAnswering(since: nil), "linear": .signInRanOut]
        let notices = GatewayNotice.notices(list: list, troubles: troubles, address: .on)
        #expect(notices.map(\.id) == ["answer:sentry", "sign-in:linear", "many-tools"])
        #expect(notices[0].title == "Sentry does not answer" && notices[0].action == .tryNow(key: "sentry") && notices[0].kind == .error)
        #expect(notices[0].text == "Chatkeep tries again every minute. Until then apps that use the address get a clear message when they use a tool of Sentry.")
        #expect(notices[1].title == "Linear has to sign in again" && notices[1].actionTitle == "Sign In…")
        #expect(notices[1].text == "Its sign-in could not be renewed. Until then apps that use the address get a clear message when they use a tool of Linear. The other connectors go on.")
        // Cloudflare API 12, Sentry 70, Docs 2: Linear is stopped and Plane is off.
        #expect(notices[2].title == "84 tools are handed on" && notices[2].action == .chooseTools(key: "sentry"))
        #expect(notices[2].text.hasPrefix("An app that uses the address reads the list of tools in every chat"))
        // An address that is on but does not answer still hands them on once it answers.
        #expect(GatewayNotice.notices(list: list, troubles: [:], address: .notAnswering).map(\.id) == ["many-tools"])

        // While the address is off, or not read yet, no tool is handed on.
        let keychain = GatewayNotice.notices(list: list, troubles: ["sentry": .keychain], address: .off)
        #expect(keychain.map(\.id) == ["keychain"])
        #expect(keychain[0].title == "Chatkeep could not read its sign-ins from the Keychain" && keychain[0].action == .tryAgain)
        #expect(keychain[0].text == "Without them it hands no tools on at the address. Unlock the Keychain of this Mac and try again.")
        #expect(GatewayNotice.notices(list: list, troubles: [:], address: .off).isEmpty)

        // Nothing is double any more: a connector that accounts also connect in Claude gets no notice.
        #expect(!GatewayNotice.notices(list: list, troubles: [:], address: .on).contains { $0.id == "twice" })

        var key = list
        key.connectors = [try connector("internal_tracker")]
        #expect(GatewayNotice.notices(list: key, troubles: ["internal_tracker": .keyRefused], address: .on).first?.actionTitle == "Change Key…")
    }

    @Test func whyAnActionCannotRun() throws {
        let list = try several()
        let claude = try #require(try Fixture.decode("claude-connectors-ls", as: ConnectorList.self).data)
        let docs = ConnectorRow.gateway(try connector("docs"))
        let tracker = ConnectorRow.gateway(try connector("internal_tracker"))
        let anthropic = ConnectorRow.inClaude(try #require(claude.connectors.first { $0.builtIn }))
        let hooks = ConnectorRow.inClaude(try #require(claude.connectors.first { $0.name == "Hooks" }))

        #expect(ConnectorActions.signInProblem(nil, list: list) == "Select a connector first.")
        #expect(ConnectorActions.signInProblem(docs, list: list) == "Docs needs no sign-in.")
        #expect(ConnectorActions.signInProblem(anthropic, list: list) == "Anthropic runs this connector. Connect it per account, in Claude.")
        #expect(ConnectorActions.signInProblem(hooks, list: list)?.hasPrefix("This connector is in Claude itself") == true)
        #expect(ConnectorActions.signInProblem(tracker, list: list) == nil)
        var noKeychain = list
        noKeychain.keychain = false
        #expect(ConnectorActions.signInProblem(tracker, list: noKeychain) == "This Mac has no Keychain Chatkeep can use.")

        #expect(ConnectorActions.signInTitle(tracker) == "Add Key")
        #expect(ConnectorActions.signInTitle(docs) == "Sign In")
        #expect(ConnectorActions.switchTitle(docs) == "Switch Off")
        #expect(ConnectorActions.switchTitle(.gateway(try connector("plane"))) == "Switch On")
        #expect(ConnectorActions.switchTitle(nil) == "Switch On or Off")

        #expect(ConnectorActions.signOutProblem(tracker) == "Chatkeep has no key for Internal tracker.")
        #expect(ConnectorActions.signOutProblem(.gateway(try connector("cloudflare_api"))) == nil)
        #expect(ConnectorActions.chooseToolsProblem(tracker) == "Give Chatkeep its key first, so it can read its tools.")
        #expect(ConnectorActions.chooseToolsProblem(docs) == nil)
        #expect(ConnectorActions.changeProblem(hooks) != nil && ConnectorActions.changeProblem(docs) == nil)

        // The whole address of a gateway connector is copied; a hidden one of an account is not.
        #expect(ConnectorActions.copyableAddress(.gateway(try connector("cloudflare_api"))) == "https://mcp.cloudflare.example/mcp?token=abc")
        #expect(ConnectorActions.copyAddressProblem(hooks)?.hasPrefix("Part of this address is hidden") == true)
        #expect(ConnectorActions.copyableAddress(hooks) == nil)
        #expect(ConnectorActions.copyAddressProblem(anthropic) == "It has no address.")
        #expect(anthropic.shownAddress.url == nil && hooks.shownAddress.masked)

        #expect(ConnectorActions.refreshProblem(isRefreshing: true) != nil && ConnectorActions.refreshProblem(isRefreshing: false) == nil)
        #expect(ConnectorActions.addProblem(list: nil) != nil && ConnectorActions.addProblem(list: list) == nil)

        let staff = ConnectorRow.inClaude(try #require(claude.connectors.first { $0.name == "Staff MCP" }))
        #expect(ConnectorActions.addPrefill(staff)?.name == "Staff MCP")
        #expect(ConnectorActions.addPrefill(staff)?.url == "https://staff-mcp.example.com/mcp")
        #expect(ConnectorActions.addPrefill(hooks)?.url == "")
        #expect(ConnectorActions.addPrefill(anthropic) == nil && ConnectorActions.addPrefill(docs) == nil)
    }

    // MARK: - Dialogs

    @Test func addAndRenameFields() throws {
        let list = try several()
        #expect(GatewayForm.addressProblem("", in: list) == nil)
        #expect(GatewayForm.addressProblem("mcp.example.com", in: list) == "Start the address with https://.")
        #expect(GatewayForm.addressProblem("http://mcp.example.com", in: list) == "Start the address with https://.")
        #expect(GatewayForm.addressProblem("http://localhost:8080/mcp", in: list) == nil)
        #expect(GatewayForm.addressProblem("https://user:pw@x.test/mcp", in: list) == "Leave out a user name, a password and a part after #.")
        #expect(GatewayForm.addressProblem("https://MCP.sentry.dev/mcp/", in: list) == "This address is in the list already, as Sentry.")
        #expect(GatewayForm.addressProblem("https://new.example.com/mcp", in: list) == nil)

        #expect(GatewayForm.nameProblem("", in: list) == nil)
        #expect(GatewayForm.nameProblem("sentry", in: list) == "Another connector has this name.")
        #expect(GatewayForm.nameProblem("Sentry", in: list, except: "sentry") == nil)
        #expect(GatewayForm.nameProblem(String(repeating: "a", count: 101), in: list) == "Use at most 100 characters, on one line.")

        let refused = { (reason: String) in ChatkeepError(kind: .failed, message: "m", reason: reason) }
        #expect(GatewayAddFailure(refused("duplicate_address"), address: "https://mcp.linear.app/mcp", list: list) == .address("This address is in the list already, as Linear."))
        #expect(GatewayAddFailure(refused("duplicate_address"), address: "https://elsewhere.test", list: list) == .address("This address is in the list already."))
        #expect(GatewayAddFailure(refused("name_taken"), address: "", list: list) == .name("Another connector has this name."))
        #expect(GatewayAddFailure(refused("unreachable"), address: "", list: list) == .nothingAnswers)
        #expect(GatewayAddFailure(refused("bad_answer"), address: "", list: list) == .other)
    }

    @Test func signInAndKeyOutcomes() {
        let refused = { (reason: String) in ChatkeepError(kind: .failed, message: "m", reason: reason) }
        #expect(GatewaySignInOutcome(refused("sign_in_refused")).words(name: "Sentry")?.title == "Sentry refused the sign-in")
        #expect(GatewaySignInOutcome(refused("sign_in_refused")).words(name: "Sentry")?.text == "Nothing changed. Sign in again and allow Chatkeep on its page.")
        #expect(GatewaySignInOutcome(refused("sign_in_timeout")).words(name: "Sentry")?.text == "The sign-in page was open for 7 minutes without an answer.")
        #expect(GatewaySignInOutcome(refused("no_sign_in")) == .needsKey)
        #expect(GatewaySignInOutcome(refused("no_sign_in")).words(name: "Sentry") == nil)
        #expect(GatewaySignInOutcome(refused("sign_in_failed")) == .other)

        #expect(GatewayKeyFailure(refused("key_refused"), name: "Internal tracker") == .key("Internal tracker does not accept this key."))
        #expect(GatewayKeyFailure(refused("unreachable"), name: "T") == .unreachable)
        #expect(GatewayKeyFailure(ChatkeepError(kind: .missingArgument, message: "m"), name: "T") == .other)
    }

    @Test func chooseTools() throws {
        let cloudflare = try connector("cloudflare_api")
        var choice = GatewayToolChoice(cloudflare)
        #expect(choice.on.count == 12 && choice.command == nil && choice.saveTitle == "Save")

        let first = cloudflare.tools[0]
        choice.set(first, on: false)
        #expect(!choice.isOn(first))
        let some = try #require(choice.command)
        #expect(some.command(.apply).argv.filter { $0.hasPrefix("--only=") }.count == 11)
        // The order of the server, not the order of the clicks.
        #expect(some.command(.apply).argv.contains("--only=tool_01"))

        for tool in cloudflare.tools { choice.set(tool, on: true) }
        #expect(choice.command?.command(.apply).argv == ["--json", "claude", "gateway", "tools", "-y", "--all", "--", "cloudflare_api"])

        // With nothing on, Save switches the connector off and keeps its choice.
        for tool in cloudflare.tools { choice.set(tool, on: false) }
        #expect(choice.noneOn && choice.saveTitle == "Save and Switch Off")
        #expect(choice.command == CLI.switchGatewayConnector("cloudflare_api", on: false))
        var off = GatewayToolChoice(try connector("plane"))
        off.set(try connector("plane").tools[0], on: false)
        #expect(off.command == nil)
    }

    // MARK: - To Do in Claude

    @Test func toDoDropsAddsThroughTheGateway() throws {
        let todo = try #require(try Fixture.decode("claude-connectors-todo", as: TodoList.self).data)
        var list = try several()
        list.connectors[1].urlShown = "https://staff-mcp.example.com/mcp/"

        let adjusted = GatewayTodo.adjust(todo, gateway: list)
        let homeItems = try #require(adjusted.accounts.first { $0.member == home }).items
        // Staff MCP goes through Chatkeep now: no account has to add it.
        #expect(homeItems.map(\.title) == ["Add connector \u{201C}Tracker\u{201D}"])
        // Nothing is double any more: an account that also connects a gateway connector in
        // Claude gets no step to remove it, and no account gets a card of its own for that.
        #expect(!adjusted.accounts.flatMap(\.items).contains { $0.action == .remove && $0.name == "Cloudflare" })
        #expect(adjusted.accounts.map(\.member) == todo.accounts.map(\.member))
        #expect(try #require(adjusted.accounts.first { $0.member == spare }).items.isEmpty)
        #expect(adjusted.count == todo.count - 1)
        #expect(adjusted.unknownAccounts == todo.unknownAccounts)

        #expect(GatewayTodo.adjust(todo, gateway: nil) == todo)
        #expect(GatewayTodo.adjust(TodoList(), gateway: list) == TodoList())
    }

    @Test func theToDoNoticeCountsAccounts() {
        #expect(TodoBanner.title(steps: 1, accounts: 1) == "1 step is left for you in Claude")
        #expect(TodoBanner.title(steps: 3, accounts: 2) == "3 steps are left for you in Claude, in 2 accounts")
        #expect(TodoBanner.usual.hasPrefix("Connectors of Anthropic and plugins belong to an account."))
    }

    // MARK: - The address

    private let zeroKey = String(repeating: "0", count: 43)

    private func address(_ name: String) throws -> GatewayAddressState {
        try #require(try Fixture.decode(name, as: GatewayAddressState.self).data)
    }

    @Test func theAddressInEachState() throws {
        let response = try Fixture.decode("claude-gateway-address-show", as: GatewayAddressState.self)
        #expect(response.command == "claude gateway address show")
        let on = try #require(response.data)
        #expect(on.settingsPath == "/Users/me/.chatkeep/gateway/address.json")
        #expect(on.address == GatewayLocalAddress(port: 47600, madeAt: at("2026-12-07T10:00:00Z"), url: "http://127.0.0.1:47600/mcp/\(zeroKey)"))
        #expect(on.service == GatewayService(
            available: true,
            agentPath: "/Users/me/Library/LaunchAgents/dev.chatkeep.gateway.plist",
            installed: true,
            running: true,
            version: "1.8.0",
            thisVersion: "1.8.0"
        ))
        #expect(on.claudeCodeCommand == "claude mcp add --transport http chatkeep http://127.0.0.1:47600/mcp/\(zeroKey)")
        #expect(GatewayAddressPart.status(on) == .on)
        #expect(GatewayAddressPart.chip(on) == GatewayChip("On", .good, symbol: "checkmark", help: "It answers on this Mac, also after a restart."))

        let none = try address("claude-gateway-address-show-none")
        #expect(none.address == nil && none.claudeCodeCommand == nil && !none.service.installed)
        #expect(GatewayAddressPart.status(none) == .off && GatewayAddressPart.chip(none) == nil)
        #expect(GatewayAddressPart.shown(none) == nil)

        let silent = try address("claude-gateway-address-show-not-answering")
        #expect(silent.service.installed && !silent.service.running && silent.service.version == nil)
        #expect(GatewayAddressPart.status(silent) == .notAnswering)
        #expect(GatewayAddressPart.chip(silent)?.text == "Not answering" && GatewayAddressPart.chip(silent)?.tone == .failure)

        let unavailable = try address("claude-gateway-address-show-not-available")
        #expect(!unavailable.service.available && unavailable.service.agentPath == nil)
        #expect(GatewayAddressPart.status(unavailable) == .off)

        let older = try address("claude-gateway-address-show-older")
        #expect(older.service.version == "1.7.2" && older.service.thisVersion == "1.8.0")
        #expect(GatewayAddressPart.status(older) == .on)

        // An address that is kept while nothing keeps it answering in the background is off.
        var kept = on
        kept.service.installed = false
        kept.service.version = nil
        #expect(GatewayAddressPart.status(kept) == .off)
    }

    @Test func theWritesOfTheAddressHoldNoKey() throws {
        let response = try Fixture.decode("claude-gateway-address-on", as: GatewayAddressReport.self)
        #expect(response.command == "claude gateway address on")
        let on = try #require(response.data)
        #expect(on.report.title == "Gateway address on" && on.report.applied.count == 2)
        #expect(on.address == GatewayLocalAddress(port: 47600, madeAt: at("2026-12-07T10:00:00Z")))
        #expect(on.address?.url == nil && on.service.installed)
        #expect(on.address?.masked == "http://127.0.0.1:47600/mcp/••••••••")
    }

    @Test func theKeyIsHiddenWhereverTheAddressShows() throws {
        let on = try address("claude-gateway-address-show")
        #expect(GatewayAddressPart.shown(on) == "http://127.0.0.1:47600/mcp/••••••••")
        #expect(GatewayAddressKey.masked(nil, port: 47601) == "http://127.0.0.1:47601/mcp/••••••••")
        #expect(GatewayAddressKey.masked("http://127.0.0.1:50000/mcp/\(zeroKey)", port: 47600) == "http://127.0.0.1:50000/mcp/••••••••")

        // A description, a dump or string interpolation never gives the key.
        var dumped = ""
        dump(on, to: &dumped)
        for text in [String(describing: on), String(reflecting: on), "\(on)", "\(on.address!)", dumped] {
            #expect(!text.contains(zeroKey))
        }
        #expect(dumped.contains("/mcp/••••••••"))

        #expect(GatewayAddressKey.redact("Nothing answers at http://127.0.0.1:47600/mcp/\(zeroKey).") == "Nothing answers at http://127.0.0.1:47600/mcp/••••••••.")
        #expect(GatewayAddressKey.redact("no address here") == "no address here")
        let leaky = ChatkeepError(
            kind: .unreadableOutput,
            message: "Bad http://127.0.0.1:47600/mcp/\(zeroKey)",
            hint: "{\"url\": \"http://127.0.0.1:47600/mcp/\(zeroKey)\"}",
            document: Data(zeroKey.utf8)
        )
        let safe = GatewayAddressKey.redact(leaky)
        #expect(!safe.message.contains(zeroKey) && safe.hint?.contains(zeroKey) == false && safe.document == nil)
        let words = GatewayAddressFailure.words(leaky)
        #expect(!words.title.contains(zeroKey) && !words.text.contains(zeroKey))
    }

    @Test func addressCommands() {
        #expect(CLI.gatewayAddress().argv == ["--json", "claude", "gateway", "address", "show"])
        #expect(!CLI.gatewayAddress().changesData)
        #expect(CLI.turnOnGatewayAddress().command(.apply).argv == ["--json", "claude", "gateway", "address", "on", "-y"])
        #expect(CLI.turnOffGatewayAddress().command(.apply).argv == ["--json", "claude", "gateway", "address", "off", "-y"])
        #expect(CLI.newGatewayAddress().command(.apply).argv == ["--json", "claude", "gateway", "address", "new", "-y"])
        #expect(CLI.gatewayAddressPort(47601).command(.apply).argv == ["--json", "claude", "gateway", "address", "port", "-y", "--", "47601"])
        #expect(CLI.turnOnGatewayAddress().command(.apply).changesData && !CLI.turnOnGatewayAddress().command(.apply).stoppable)
    }

    @Test func whichAddressActionsCanRun() throws {
        let on = try address("claude-gateway-address-show")
        let none = try address("claude-gateway-address-show-none")
        let silent = try address("claude-gateway-address-show-not-answering")
        let unavailable = try address("claude-gateway-address-show-not-available")

        // Off: only Turn On, and Change Port, which makes an address on its port.
        #expect(GatewayAddressPart.turnOnProblem(none, busy: false) == nil)
        #expect(GatewayAddressPart.turnOffProblem(none, busy: false) == "The address is off already.")
        #expect(GatewayAddressPart.newAddressProblem(none, busy: false) == "There is no address yet. Turn it on first.")
        #expect(GatewayAddressPart.portProblem(none, busy: false) == nil)
        #expect(GatewayAddressPart.copyAddressProblem(none) == "There is no address yet. Turn it on first.")
        #expect(GatewayAddressPart.copyCommandProblem(none) == "There is no address yet. Turn it on first.")
        #expect(GatewayAddressPart.copyableAddress(none) == nil)
        #expect(GatewayAddressPart.port(none) == 47600)

        // On, answering or not: everything but Turn On.
        for state in [on, silent] {
            #expect(GatewayAddressPart.turnOnProblem(state, busy: false) == "The address is on already.")
            #expect(GatewayAddressPart.turnOffProblem(state, busy: false) == nil)
            #expect(GatewayAddressPart.newAddressProblem(state, busy: false) == nil)
            #expect(GatewayAddressPart.portProblem(state, busy: false) == nil)
            #expect(GatewayAddressPart.copyAddressProblem(state) == nil && GatewayAddressPart.copyCommandProblem(state) == nil)
        }
        #expect(GatewayAddressPart.copyableAddress(on) == "http://127.0.0.1:47600/mcp/\(zeroKey)")

        // Not available: the changes are switched off and say why.
        let reason = "Chatkeep cannot keep the address answering on this Mac."
        #expect(GatewayAddressPart.turnOnProblem(unavailable, busy: false) == reason)
        #expect(GatewayAddressPart.turnOffProblem(unavailable, busy: false) == reason)
        #expect(GatewayAddressPart.newAddressProblem(unavailable, busy: false) == reason)
        #expect(GatewayAddressPart.portProblem(unavailable, busy: false) == reason)

        // While the page starts it again by itself, and before it is read.
        #expect(GatewayAddressPart.turnOffProblem(on, busy: true) == "Chatkeep is starting the address again.")
        #expect(GatewayAddressPart.newAddressProblem(on, busy: true) == "Chatkeep is starting the address again.")
        #expect(GatewayAddressPart.turnOnProblem(nil, busy: false) == "Chatkeep is still reading the address.")
        #expect(GatewayAddressPart.copyAddressProblem(nil) == "Chatkeep is still reading the address.")
        // Copying needs no change, so it works while the address is started again.
        #expect(GatewayAddressPart.copyAddressProblem(on) == nil)
    }

    @Test func anotherVersionAtTheAddressIsTakenOverOnce() throws {
        let older = try address("claude-gateway-address-show-older")
        #expect(GatewayAddressPart.takesOver(older, alreadyTried: false))
        // Never twice in one run, so a failure does not loop.
        #expect(!GatewayAddressPart.takesOver(older, alreadyTried: true))
        // The same version, nothing answering, nothing installed, or not available: nothing to do.
        #expect(!GatewayAddressPart.takesOver(try address("claude-gateway-address-show"), alreadyTried: false))
        #expect(!GatewayAddressPart.takesOver(try address("claude-gateway-address-show-not-answering"), alreadyTried: false))
        #expect(!GatewayAddressPart.takesOver(try address("claude-gateway-address-show-none"), alreadyTried: false))
        var byHand = older
        byHand.service.installed = false
        #expect(!GatewayAddressPart.takesOver(byHand, alreadyTried: false))
        // A newer chatkeep that answers is taken over too: the app runs this one.
        var newer = older
        newer.service.version = "1.9.0"
        #expect(GatewayAddressPart.takesOver(newer, alreadyTried: false))
    }

    @Test func thePortField() {
        #expect(GatewayPortForm.port("47601") == 47601)
        #expect(GatewayPortForm.port(" 1024 ") == 1024 && GatewayPortForm.port("65535") == 65535)
        #expect(GatewayPortForm.port("1023") == nil && GatewayPortForm.port("65536") == nil && GatewayPortForm.port("4760a") == nil)
        #expect(GatewayPortForm.problem("") == nil)
        #expect(GatewayPortForm.problem("80") == "Use a whole number from 1024 to 65535.")
        #expect(GatewayPortForm.problem("47.6") == "Use a whole number from 1024 to 65535.")
        #expect(GatewayPortForm.problem("50000") == nil)
        #expect(GatewayPortForm.takenProblem(47601) == "Another program uses port 47601. Pick another one.")
    }

    @Test func addressFailuresInPlainWords() {
        let refused = { (reason: String) in ChatkeepError(kind: .failed, message: "Port 47600 on this computer is in use by another program.", reason: reason) }
        #expect(GatewayRefusal(refused("port_taken")) == .portTaken)
        #expect(GatewayRefusal(refused("address_unreadable")) == .addressUnreadable)

        let taken = refused("port_taken")
        #expect(GatewayAddressFailure(taken) == .portTaken && GatewayAddressFailure(taken).actionTitle == "Change Port…")
        #expect(GatewayAddressFailure.words(taken) == ("Another program uses the port of the address", "Nothing changed. Pick another port."))

        let unreadable = refused("address_unreadable")
        #expect(GatewayAddressFailure(unreadable) == .unreadable && GatewayAddressFailure(unreadable).actionTitle == "New Address…")
        #expect(GatewayAddressFailure.words(unreadable).title == "Chatkeep cannot read its address")

        let other = ChatkeepError(kind: .failed, message: "Disk full.", hint: "Free some room.")
        #expect(GatewayAddressFailure(other) == .other && GatewayAddressFailure(other).actionTitle == nil)
        #expect(GatewayAddressFailure.words(other) == ("Disk full.", "Free some room."))
    }
}
