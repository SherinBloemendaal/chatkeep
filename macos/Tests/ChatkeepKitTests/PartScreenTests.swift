@testable import ChatkeepKit
import Foundation
import Testing

/// The sidebar with one screen per part, and what those screens work out from the lists.
struct PartScreenTests {
    // MARK: - Sidebar

    @Test func theSidebarListsEveryScreenInItsGroup() {
        #expect(Screen.screens(in: .chats) == [.projects, .queue, .history, .stats])
        #expect(Screen.screens(in: .claudeDesktopApp) == [.accounts, .chats, .tasks, .environments, .connectors, .plugins, .todo])
        #expect(Screen.screens(in: .pinned) == [.activity, .maintenance])
        #expect(Screen.Group.allCases.flatMap { Screen.screens(in: $0) } == Screen.allCases)
        #expect(Screen.Group.claudeDesktopApp.heading == "Claude Desktop App")
        #expect(Screen.Group.chats.heading == nil && Screen.Group.pinned.heading == nil)
        #expect(Screen.todo.title == "To do in Claude")
        #expect(Screen.accounts.title == "Accounts")
        #expect([Screen.chats, .tasks, .environments].map(\.title) == ["Chats", "Scheduled tasks", "Environments"])
    }

    /// Every screen has a shortcut: Command-1 to Command-9 for the first nine in sidebar order,
    /// Command-0 for the tenth, then Option-Command-1 upward. No two screens share one.
    @Test func everyScreenHasAShortcut() {
        #expect(Screen.projects.shortcut == ScreenShortcut(key: "1"))
        #expect(Screen.accounts.shortcut == ScreenShortcut(key: "5"))
        #expect(Screen.connectors.shortcut == ScreenShortcut(key: "9"))
        #expect(Screen.plugins.shortcut == ScreenShortcut(key: "0"))
        #expect(Screen.todo.shortcut == ScreenShortcut(key: "1", option: true))
        #expect(Screen.activity.shortcut == ScreenShortcut(key: "2", option: true))
        #expect(Screen.maintenance.shortcut == ScreenShortcut(key: "3", option: true))
        let shortcuts = Screen.allCases.compactMap(\.shortcut)
        #expect(Set(shortcuts).count == Screen.allCases.count)
        // The scheme ends at Option-Command-9: a screen past the nineteenth gets none.
        #expect(Screen.shortcut(at: 18) == ScreenShortcut(key: "9", option: true))
        #expect(Screen.shortcut(at: 19) == nil)
        #expect(Screen.shortcut(at: 40) == nil)
    }

    /// The arrow keys go through every screen in sidebar order, the pinned ones at the bottom
    /// too, and stop at either end.
    /// What Up and Down do in the sidebar: the list moves within itself; across the edge to the
    /// pinned rows, and between them, the sidebar moves; Down on the last row does nothing.
    @Test func whatTheArrowKeysDo() {
        #expect(Screen.arrowKey(from: .stats, below: true) == .list)
        #expect(Screen.arrowKey(from: .projects, below: false) == .list)
        #expect(Screen.arrowKey(from: .todo, below: true) == .move(.activity))
        #expect(Screen.arrowKey(from: .activity, below: false) == .move(.todo))
        #expect(Screen.arrowKey(from: .activity, below: true) == .move(.maintenance))
        #expect(Screen.arrowKey(from: .maintenance, below: true) == .stay)
        #expect(Screen.arrowKey(from: .maintenance, below: false) == .move(.activity))
        // With a modifier key held the sidebar leaves the key alone.
        #expect(Screen.arrowKey(from: .todo, below: true, withModifier: true) == .list)
        #expect(Screen.arrowKey(from: .maintenance, below: true, withModifier: true) == .list)
    }

    @Test func theArrowKeysReachThePinnedScreens() {
        #expect(Screen.todo.neighbor(below: true) == .activity)
        #expect(Screen.activity.neighbor(below: true) == .maintenance)
        #expect(Screen.maintenance.neighbor(below: true) == nil)
        #expect(Screen.activity.neighbor(below: false) == .todo)
        #expect(Screen.projects.neighbor(below: false) == nil)
        #expect(Screen.stats.neighbor(below: true) == .accounts)
    }

    /// A decision is an orange count on the screen of its part, steps left are a grey one, and
    /// nothing shows no badge. Accounts has no badge of its own.
    @Test func theBadgesTellDecisionsFromSteps() {
        let counts = SidebarCounts(queue: 2, chatDecisions: 3, taskDecisions: 1, environmentDecisions: 5, todoSteps: 4)
        #expect(counts.badge(for: .queue) == .steps(2))
        #expect(counts.badge(for: .chats) == .decisions(3))
        #expect(counts.badge(for: .tasks) == .decisions(1))
        #expect(counts.badge(for: .environments) == .decisions(5))
        #expect(counts.badge(for: .todo) == .steps(4))
        #expect(counts.badge(for: .chats)?.needsDecision == true)
        #expect(counts.badge(for: .todo)?.needsDecision == false)
        for screen in [Screen.projects, .history, .stats, .accounts, .connectors, .plugins, .activity, .maintenance] {
            #expect(counts.badge(for: screen) == nil)
        }

        let quiet = SidebarCounts()
        #expect(Screen.allCases.allSatisfy { quiet.badge(for: $0) == nil })

        #expect(SidebarBadge.decisions(1).spoken == "1 decision waiting")
        #expect(SidebarBadge.steps(4).spoken == "4 steps left")
        #expect(SidebarBadge.steps(4).count == 4)
    }

    /// The badges count the items whose status is `to_decide`, per part, over every profile.
    @Test func theBadgesCountWhatWaitsForADecisionPerPart() throws {
        let items = try #require(try Fixture.decode("claude-sync-items", as: SyncItems.self).data)
        let counts = SidebarCounts(queue: 1, items: items, todoSteps: 2)
        #expect(counts.badge(for: .chats) == .decisions(1))
        #expect(counts.badge(for: .tasks) == .decisions(1))
        #expect(counts.badge(for: .environments) == .decisions(1))
        #expect(counts.badge(for: .accounts) == nil)
        #expect(counts.badge(for: .queue) == .steps(1))
        // Before the items are read there is nothing to count.
        #expect(SidebarCounts(items: nil).badge(for: .chats) == nil)
    }

    // MARK: - Accounts

    @Test func anAccountSyncsInTheProfilesThatListIt() throws {
        let profiles = try #require(try Fixture.decode("claude-sync-profiles", as: SyncProfiles.self).data)
        #expect(profiles.names(containing: "31aa22bb-0000-4000-8000-000000000031/d60c0c0c-0000-4000-8000-0000000000d6") == ["main"])
        #expect(profiles.names(containing: "31aa22bb-0000-4000-8000-000000000031/other").isEmpty)
    }

    // MARK: - Connectors and plugins per account

    @Test func whereAConnectorComesFrom() throws {
        let list = try #require(try Fixture.decode("claude-connectors-ls", as: ConnectorList.self).data)
        func origin(_ name: String) throws -> Connector.Origin {
            try #require(list.connectors.first { $0.name == name }).origin
        }
        #expect(try origin("Claude Docs") == .anthropic)
        #expect(try origin("Plane") == .custom)
        // An account's connector stays custom when it is local too.
        #expect(try origin("Tracker") == .custom)
        #expect(try origin("Books") == .desktopApp)
        #expect(try origin("notes") == .server)
        #expect(Connector.Origin.desktopApp.title == "Desktop app")
    }

    /// The banner counts the rows an account lacks, and names the accounts that cannot be told.
    @Test func whatIsNotInEveryAccount() throws {
        let connectors = try #require(try Fixture.decode("claude-connectors-ls", as: ConnectorList.self).data)
        #expect(connectors.notInEveryAccount == 3)
        #expect(connectors.connectors.filter(\.isMissingSomewhere).map(\.name) == ["Hooks", "Staff MCP", "Tracker"])
        #expect(connectors.unknownAccounts.map(\.label) == ["c051b75b"])

        let plugins = try #require(try Fixture.decode("claude-plugins-ls", as: PluginList.self).data)
        #expect(plugins.notInEveryAccount == 2)
    }

    @Test func aStepSaysWhatToDoWithTheName() throws {
        let connectors = try #require(try Fixture.decode("claude-connectors-todo", as: TodoList.self).data)
        let plugins = try #require(try Fixture.decode("claude-plugins-todo", as: TodoList.self).data)
        let work = try #require(connectors.accounts.first { $0.label == "Work" })
        #expect(work.items.map(\.title) == ["Add connector \u{201C}Hooks\u{201D}", "Remove connector \u{201C}Tracker\u{201D}"])
        #expect(work.items.map(\.copyAddressTitle) == ["Copy address", "Copy address"])
        let install = try #require(plugins.accounts.flatMap(\.items).first)
        #expect(install.title == "Install plugin \u{201C}\(install.name)\u{201D}")
        #expect(install.copyAddressTitle == "Copy marketplace address")

        var removal = install
        removal.action = .remove
        #expect(removal.title == "Uninstall plugin \u{201C}\(install.name)\u{201D}")
        // The steps of both lists add up for the sidebar badge.
        #expect(connectors.merging(plugins).count == connectors.count + plugins.count)
    }

    // MARK: - Activity

    private static let mixedLog = """
    {"ok":true,"command":"claude sync log","dry_run":false,"results":[{"tool":"claude","data":{"entries":[
    {"at":"2026-12-02T11:05:00Z","profile":null,"action":"remove_local","chat":null,"title":"old-tracker","account":null,"kind":"connector","source":"manual","changed":[],"times":1},
    {"at":"2026-12-03T09:16:00Z","profile":"everything","action":"add","chat":"env:infra","title":"infra review","account":"a/o","kind":"environment","source":"manual","changed":[],"times":1},
    {"at":"2026-12-03T09:17:00Z","profile":"everything","action":"remove","chat":"task:daily","title":"Daily mail round","account":"a/o","kind":"task","source":"watch","changed":[],"times":2},
    {"at":"2026-12-03T11:52:00Z","profile":"everything","action":"update","chat":"c1","title":"Webhook retries","account":"a/o","kind":"chat","source":"watch","changed":["title"],"times":3},
    {"at":"2026-12-03T12:04:00Z","action":"make_local","title":"Linear","kind":"connector"},
    {"at":"2026-12-03T12:05:00Z","action":"make_local","title":"spark","kind":"plugin","source":"manual"},
    {"at":"2026-12-03T12:06:00Z","action":"add","title":"New thing","kind":"widget","source":"manual","changed":[],"times":1},
    {"at":"2026-12-03T12:07:00Z","title":"A row without an action","kind":"chat"},
    {"at":"2026-12-03T12:08:00Z","action":"note","title":"3 chats wait","kind":null,"source":"watch","changed":[],"times":4}
    ]}}]}
    """

    /// Rows about connectors and plugins may leave out what only a sync row has; a row of a kind
    /// this app does not know still shows, and a row it cannot read at all is skipped.
    @Test func theActivityListReadsEveryRowItCan() throws {
        let log = try #require(try EnvelopeDecoder.decode(Data(Self.mixedLog.utf8), as: SyncLog.self).data)
        #expect(log.entries.count == 8)
        #expect(!log.entries.contains { $0.title == "A row without an action" })

        let linear = try #require(log.entries.first { $0.title == "Linear" })
        #expect(linear.action == .makeLocal)
        #expect(linear.part == .connectors)
        #expect(linear.source == nil && linear.profile == nil && linear.account == nil)
        #expect(linear.changed.isEmpty && linear.times == 1)

        let widget = try #require(log.entries.first { $0.title == "New thing" })
        #expect(widget.kind == .unknown("widget"))
        #expect(widget.part == nil)

        let old = try #require(log.entries.first { $0.title == "old-tracker" })
        #expect(old.action == .removeLocal)
        #expect(SyncLog.Entry.Action(rawValue: "made_local") == .unknown("made_local"))
    }

    @Test func theActivityFilterShowsOnePart() throws {
        let log = try #require(try EnvelopeDecoder.decode(Data(Self.mixedLog.utf8), as: SyncLog.self).data)
        func titles(_ filter: ActivityFilter) -> [String] {
            filter.rows(log).compactMap(\.title)
        }
        // Newest first, every row under All, also the ones of no part.
        #expect(titles(.all) == ["3 chats wait", "New thing", "spark", "Linear", "Webhook retries", "Daily mail round", "infra review", "old-tracker"])
        #expect(titles(.part(.connectors)) == ["Linear", "old-tracker"])
        #expect(titles(.part(.plugins)) == ["spark"])
        #expect(titles(.part(.chats)) == ["Webhook retries"])
        #expect(titles(.part(.tasks)) == ["Daily mail round"])
        #expect(titles(.part(.environments)) == ["infra review"])

        #expect(ActivityFilter.allCases.map(\.title) == ["All", "Chats", "Scheduled tasks", "Environments", "Connectors", "Plugins"])
        #expect(ActivityFilter.part(.plugins).emptyTitle == "No plugin activity")
        #expect(ActivityFilter.part(.plugins).emptyText == "Nothing was installed or removed yet.")
        #expect(ActivityFilter.all.emptyTitle == "No activity yet")
        #expect(ActivityPart.tasks.label == "Task")
    }

    /// A row from a tool that writes no kind is a chat, so it shows under Chats.
    @Test func anOldRowWithoutAKindIsAChat() throws {
        let log = try #require(try Fixture.decode("claude-sync-log", as: SyncLog.self).data)
        #expect(log.entries.map(\.part) == [.chats, .tasks])
        let entry = SyncLog.Entry(at: nil, profile: nil, action: .add, chat: nil, kind: nil, title: nil, account: nil, source: .manual, changed: [], times: 1)
        #expect(entry.part == .chats)
    }
}
