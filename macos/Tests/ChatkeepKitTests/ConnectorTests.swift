@testable import ChatkeepKit
import Foundation
import Testing

/// `claude connectors` and `claude plugins`: the examples of docs/json.md decoded, the argv of
/// every command, and what the page works out from the lists.
struct ConnectorTests {
    private let work = "310c27f1-df40-42ae-b1c7-e12574811802/d68212da-94ca-4311-9743-1c72b0f9362b"
    private let home = "9efbfc68-3574-4c71-94bc-b94c905d05d0/3ab1ac9b-9a6b-4b53-9ca1-4205d57ee19d"

    @Test func connectorListWithAccountsAndLocalServers() throws {
        let response = try Fixture.decode("claude-connectors-ls", as: ConnectorList.self)
        #expect(response.command == "claude connectors ls")
        let list = try #require(response.data)

        #expect(list.accounts.map(\.label) == ["Work", "Home", "c051b75b"])
        #expect(list.accounts.map(\.known) == [true, true, false])
        #expect(list.accounts[0].signedIn)
        #expect(list.accounts[0].seenAt == ISO8601DateFormatter().date(from: "2026-12-02T17:00:00Z"))
        #expect(list.accounts[2].seenAt == nil)
        #expect(list.claudeCommand == "/Users/me/bin/claude")

        let plane = try #require(list.connectors.first { $0.name == "Plane" })
        #expect(plane.url == "https://mcp.plane.so/http/mcp")
        #expect(plane.accounts.map(\.member) == [work, home])
        #expect(plane.canMakeLocal && !plane.needsUrl && !plane.canRemoveLocal)
        #expect(plane.suggestedName == "plane")
        #expect(plane.inClaudeCode == nil)

        // An address that may hold a secret arrives with that part left out, and says so.
        let hooks = try #require(list.connectors.first { $0.name == "Hooks" })
        #expect(hooks.url == "https://....example.com/mcp?...")
        #expect(hooks.urlMasked && hooks.needsUrl)
        #expect(hooks.missingIn == [work])

        // A connector that is local too names the accounts where it now exists twice.
        let tracker = try #require(list.connectors.first { $0.name == "Tracker" })
        #expect(tracker.inClaudeCode?.name == "tracker")
        #expect(tracker.duplicateIn == [work])
        #expect(tracker.canRemoveLocal && !tracker.canMakeLocal)
        #expect(tracker.makeLocalBlocked == "Already local as tracker.")

        let books = try #require(list.connectors.first { $0.name == "Books" })
        #expect(books.local.map(\.source) == [.desktopConfig])
        #expect(books.local.first?.removable == false)
        #expect(books.removeLocalBlocked?.contains("Claude app") == true)

        let docs = try #require(list.connectors.last)
        #expect(docs.builtIn && !docs.canMakeLocal)
    }

    @Test func presenceTellsHasMissingAndUnknownApart() throws {
        let list = try #require(try Fixture.decode("claude-connectors-ls", as: ConnectorList.self).data)
        let (work, home, spare) = (list.accounts[0], list.accounts[1], list.accounts[2])
        let hooks = try #require(list.connectors.first { $0.name == "Hooks" })
        #expect(hooks.presence(in: home) == .has)
        #expect(hooks.presence(in: work) == .missing)
        #expect(hooks.presence(in: spare) == .unknown)

        // What comes with the account, or is local only, is never "missing" anywhere.
        let docs = try #require(list.connectors.first { $0.builtIn })
        #expect(docs.presence(in: work) == .has)
        #expect(docs.presence(in: spare) == .notApplicable)
        let notes = try #require(list.connectors.first { $0.name == "notes" })
        #expect(list.accounts.map { notes.presence(in: $0) } == [.notApplicable, .notApplicable, .notApplicable])

        let plugins = try #require(try Fixture.decode("claude-plugins-ls", as: PluginList.self).data)
        let spark = try #require(plugins.plugins.first { $0.name == "spark" })
        #expect(plugins.accounts.map { spark.presence(in: $0) } == [.missing, .has, .unknown])
    }

    @Test func pluginListWithSourcesAndSkills() throws {
        let response = try Fixture.decode("claude-plugins-ls", as: PluginList.self)
        #expect(response.command == "claude plugins ls")
        let list = try #require(response.data)

        let spark = try #require(list.plugins.first { $0.name == "spark" })
        #expect(spark.title == "Spark")
        #expect(spark.isUploaded)
        #expect(spark.sources == [.cached])
        #expect(spark.installName == "spark")
        #expect(spark.accounts.first?.cached == true)
        #expect(spark.local == nil && spark.canMakeLocal)

        let engineering = try #require(list.plugins.first { $0.name == "engineering" })
        #expect(engineering.local?.id == "engineering@knowledge-work-plugins")
        #expect(engineering.local?.enabled == true)
        #expect(engineering.sources == [.upstream, .cached])
        #expect(engineering.upstreamUrl == "https://github.com/anthropics/knowledge-work-plugins")
        #expect(engineering.canRemoveLocal && !engineering.canMakeLocal)

        #expect(list.skills.local == 1)
        #expect(list.skills.accounts.first?.own == ["house-style"])
    }

    @Test func toDoListsMergePerAccount() throws {
        let connectors = try #require(try Fixture.decode("claude-connectors-todo", as: TodoList.self).data)
        let plugins = try #require(try Fixture.decode("claude-plugins-todo", as: TodoList.self).data)

        let workItems = try #require(connectors.accounts.first { $0.member == work }).items
        let hooks = try #require(workItems.first { $0.name == "Hooks" })
        #expect(hooks.action == .add && hooks.kind == .connector)
        #expect(hooks.verb == "Add connector")
        // A hidden address is not for pasting, and no link carries it.
        #expect(hooks.urlMasked && hooks.copyableURL == nil)
        #expect(hooks.webLink == URL(string: "https://claude.ai/customize/connectors"))
        #expect(hooks.appLink == URL(string: "claude://claude.ai/customize/connectors"))
        let drop = try #require(workItems.first { $0.action == .remove })
        #expect(drop.verb == "Remove connector" && drop.name == "Tracker")
        #expect(drop.webLink?.query() == "connector=5d0c6f2e-0d57-4a8e-9a55-2f1c0a6b7e11")

        let merged = connectors.merging(plugins)
        let mergedWork = try #require(merged.accounts.first { $0.member == work })
        let pluginItems = try #require(plugins.accounts.first { $0.member == work }).items
        #expect(pluginItems.map(\.name) == ["Engineering", "Spark"])
        // Engineering is installed on this Mac already, and the reason says so.
        #expect(pluginItems[0].reason.contains("Local on this machine"))
        #expect(mergedWork.items == workItems + pluginItems)
        #expect(mergedWork.items.last?.verb == "Add plugin")
        #expect(mergedWork.items.last?.copyableURL == nil)
        #expect(merged.unknownAccounts.count == Set(merged.unknownAccounts).count)
        #expect(merged.count == connectors.count + plugins.count)
        #expect(merged.open.allSatisfy { !$0.items.isEmpty })
        #expect(TodoList().merging(TodoList()).count == 0)
    }

    @Test func onlyLinksToClaudeAreOpened() throws {
        var item = try #require(try Fixture.decode("claude-plugins-todo", as: TodoList.self).data?.accounts.first?.items.first)
        #expect(item.webLink == ClaudeSettingsPage.plugins.webURL)
        #expect(item.appLink == ClaudeSettingsPage.plugins.appURL)
        item.webUrl = "https://example.com/customize/plugins"
        item.appUrl = "file:///Applications"
        #expect(item.webLink == nil)
        #expect(item.appLink == nil)
        item.webUrl = "http://claude.ai/customize/plugins"
        #expect(item.webLink == nil)
        #expect(ClaudeSettingsPage.connectors.webURL.absoluteString == "https://claude.ai/customize/connectors")
        #expect(ClaudeSettingsPage.connectors.appURL.absoluteString == "claude://claude.ai/customize/connectors")
    }

    @Test func previewsCarryWhoIsReached() throws {
        let connector = try Fixture.decode("claude-connectors-make-local", as: ConnectorReport.self)
        #expect(connector.command == "claude connectors make-local")
        #expect(connector.dryRun)
        let plan = try #require(connector.data)
        #expect(plan.report.title == "Make connector local")
        #expect(plan.localName == "plane")
        #expect(plan.affectedAccounts == ["Work", "Home", "c051b75b"])
        #expect(plan.nextStep?.contains("/mcp") == true)
        #expect(plan.report.warnings.first?.contains("every account on this machine") == true)

        let plugin = try #require(try Fixture.decode("claude-plugins-make-local", as: PluginReport.self).data)
        #expect(plugin.plugin == "spark")
        #expect(plugin.source == .cached)
        #expect(plugin.commands.count == 1)
        #expect(plugin.affectedAccounts.count == 3)
    }

    @Test func commands() {
        #expect(CLI.connectors().argv == ["--json", "claude", "connectors", "ls"])
        #expect(CLI.plugins().argv == ["--json", "claude", "plugins", "ls"])
        #expect(CLI.connectorsTodo().argv == ["--json", "claude", "connectors", "todo"])
        #expect(CLI.pluginsTodo(account: "Work").argv == ["--json", "claude", "plugins", "todo", "--account=Work"])
        #expect(CLI.connectors().changesData == false)

        let plain = CLI.makeConnectorLocal("https://mcp.plane.so/http/mcp")
        #expect(plain.command(.preview).argv
            == ["--json", "claude", "connectors", "make-local", "-n", "--", "https://mcp.plane.so/http/mcp"])
        #expect(plain.command(.preview).changesData == false)
        #expect(plain.command(.apply).changesData)
        // A value never stands where it could be read as a flag.
        let full = CLI.makeConnectorLocal("local:x", name: "-odd", url: "https://h.test/mcp?token=1", transport: .sse)
        #expect(full.command(.apply).argv == [
            "--json", "claude", "connectors", "make-local", "-y",
            "--name=-odd", "--url=https://h.test/mcp?token=1", "--transport=sse", "--", "local:x",
        ])
        #expect(CLI.makeConnectorLocal("k", name: "", url: "").command(.apply).argv
            == ["--json", "claude", "connectors", "make-local", "-y", "--", "k"])
        #expect(CLI.removeLocalConnector("plane").command(.apply).argv
            == ["--json", "claude", "connectors", "remove-local", "-y", "--", "plane"])
        #expect(CLI.makePluginLocal("spark@My Uploads").command(.preview).argv
            == ["--json", "claude", "plugins", "make-local", "-n", "--", "spark@My Uploads"])
        #expect(CLI.makePluginLocal("design@x", from: .cached).command(.apply).argv
            == ["--json", "claude", "plugins", "make-local", "-y", "--from=cached", "--", "design@x"])
        #expect(CLI.removeLocalPlugin("spark@chatkeep-local").command(.apply).argv
            == ["--json", "claude", "plugins", "remove-local", "-y", "--", "spark@chatkeep-local"])
    }

    @Test func aMenuItemThatIsSwitchedOffSaysWhyInItsTitle() {
        #expect(MenuTitle.make("Make local…", unavailable: nil) == "Make local…")
        #expect(MenuTitle.make("Make local…", unavailable: "Already local as plane.") == "Make local: Already local as plane")
        // A reason keeps its own capitals and sentences; only the last full stop goes.
        #expect(MenuTitle.make("Make local…", unavailable: "Anthropic runs this connector itself. It comes with the account.")
            == "Make local: Anthropic runs this connector itself. It comes with the account")
        #expect(MenuTitle.make("Copy name", unavailable: "") == "Copy name")
    }

    @Test func aRowWithSeveralLocalServersOffersEachByName() throws {
        let document = Data(#"""
        {"ok": true, "command": "claude connectors ls", "dry_run": false, "results": [{"tool": "claude", "data": {
          "accounts": [], "claude_command": null, "connectors": [{
            "key": "https://mcp.plane.so/http/mcp", "name": "Plane", "url": "https://mcp.plane.so/http/mcp",
            "url_masked": false, "built_in": false, "accounts": [], "missing_in": [], "duplicate_in": [],
            "local": [
              {"name": "alpha", "source": "claude_code", "transport": "http", "removable": true},
              {"name": "bad name", "source": "claude_code", "transport": "http", "removable": false},
              {"name": "beta", "source": "claude_code", "transport": "http", "removable": true},
              {"name": "Books", "source": "desktop_config", "transport": "stdio", "removable": false}],
            "suggested_name": "plane", "can_make_local": false, "make_local_blocked": "Already local as alpha.",
            "needs_url": false, "can_remove_local": true, "remove_local_blocked": null}]}}]}
        """#.utf8)
        let row = try #require(try EnvelopeDecoder.decode(document, as: ConnectorList.self).data?.connectors.first)
        #expect(row.removableServers.map(\.name) == ["alpha", "beta"])
        // The name goes to the tool, never the row: the row has two servers.
        #expect(CLI.removeLocalConnector(row.removableServers[1].name).command(.apply).argv
            == ["--json", "claude", "connectors", "remove-local", "-y", "--", "beta"])
    }

    @Test func theEvidenceBehindARowIsDated() throws {
        let list = try #require(try Fixture.decode("claude-connectors-ls", as: ConnectorList.self).data)
        let (work, home, spare) = (list.accounts[0], list.accounts[1], list.accounts[2])
        #expect(work.records == 1 && home.records == 1 && spare.records == nil)
        let plane = try #require(list.connectors.first { $0.name == "Plane" })
        #expect(plane.lastSeen(in: work) == work.seenAt)
        #expect(plane.lastSeen(in: home) == home.seenAt)
        #expect(plane.lastSeen(in: spare) == nil)
        // The preview names the program that would run.
        let plan = try #require(try Fixture.decode("claude-connectors-make-local", as: ConnectorReport.self).data)
        #expect(plan.claudeCommand == "/Users/me/bin/claude")
        #expect(plan.command == "claude mcp add --transport http --scope user -- plane https://mcp.plane.so/http/mcp")
        let plugin = try #require(try Fixture.decode("claude-plugins-make-local", as: PluginReport.self).data)
        #expect(plugin.claudeCommand == "/Users/me/bin/claude")
    }

    @Test func localServerNames() {
        #expect(LocalServerName.isValid("its-a_plan2"))
        #expect(!LocalServerName.isValid("Plane Test"))
        #expect(!LocalServerName.isValid(""))
        #expect(!LocalServerName.isValid("café"))
        // A name that starts with a dash could be read as a flag.
        #expect(!LocalServerName.isValid("-plane"))
    }

    @Test func aNewerToolsWordsDoNotBreakTheLists() throws {
        let document = Data(#"""
        {"ok": true, "command": "claude connectors todo", "dry_run": false, "results": [{"tool": "claude", "data": {
          "accounts": [{"account": "a", "organization": "o", "member": "a/o", "label": "A", "signed_in": false, "items": [
            {"action": "rename", "kind": "skill", "name": "X", "url": null, "url_masked": false,
             "reason": "r", "steps": "s", "web_url": "https://claude.ai/x", "app_url": "claude://claude.ai/x"}]}],
          "unknown_accounts": []}}]}
        """#.utf8)
        let item = try #require(try EnvelopeDecoder.decode(document, as: TodoList.self).data?.accounts.first?.items.first)
        #expect(item.action == .unknown("rename"))
        #expect(item.verb == "Rename skill")
    }
}
