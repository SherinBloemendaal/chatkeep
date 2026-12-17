@testable import ChatkeepKit
import Foundation
import Testing

/// `claude sync items` and what the Chats, Scheduled Tasks and Environments screens make of it.
struct SyncItemsTests {
    private static let a = "31aa22bb-0000-4000-8000-000000000031/d60c0c0c-0000-4000-8000-0000000000d6"
    private static let b = "5d2c8e11-0b7a-4c3e-9a51-6a1f1f0c2b77/77c1d9a2-51f0-4a3b-8e0d-2f1b6d3c9a10"
    private static let c = "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a"

    private func items() throws -> SyncItems {
        try #require(try Fixture.decode("claude-sync-items", as: SyncItems.self).data)
    }

    // MARK: - Decoding

    @Test func everyPartOfEveryProfileIsRead() throws {
        let items = try items()
        #expect(items.profiles.map(\.name) == ["work", "side"])
        let work = items.profiles[0]
        #expect(work.error == nil)
        #expect(work.accounts == [Self.a, Self.b])
        #expect(work.chats.count == 6 && work.tasks.count == 4 && work.environments.count == 3)

        let plan = try #require(work.chats.first)
        #expect(plan.kind == .chat)
        #expect(plan.status == .waits)
        #expect(plan.waits == [.appOpen])
        #expect(plan.folder == "/Users/me/projects/api")
        #expect(plan.changedAt != nil)
        #expect(plan.holding(Self.a)?.state == .listed)
        #expect(plan.holding(Self.c) == nil)

        let nightly = try #require(work.tasks.first { $0.key == "task:nightly" })
        #expect(nightly.changedAt == nil)
        #expect(nightly.schedule?.cron == "0 2 * * *")
        #expect(nightly.lastRun != nil)
        #expect(nightly.holding(Self.b)?.cloudLinked == true)
        #expect(nightly.holding(Self.b)?.enabled == false)
        #expect(nightly.keptOffInCloud == [Self.b])

        let imported = try #require(work.tasks.first { $0.key == "task:mail-imported" })
        #expect(imported.status == .leftAlone)
        #expect(imported.importedFrom == "task:mail")
        #expect(imported.holding(Self.b)?.state == .imported)

        let once = try #require(work.tasks.first { $0.key == "task:once" })
        #expect(once.schedule?.cron == nil && once.schedule?.fireAt != nil)
        #expect(once.lastRun == nil)

        let api = try #require(work.environments.first)
        #expect(api.status == .toDecide)
        #expect(api.holding(Self.b)?.state == .differs)
        #expect(api.environment?.name == "Api")
        #expect(api.environment?.lastUsed != nil)
        #expect(work.environments.map(\.status) == [.toDecide, .waits, .keptApart])
    }

    /// A word from a newer tool shows as written instead of breaking the list, and `unknown`
    /// is the word for a list that cannot be read, not a word this app does not know.
    @Test func unknownWordsShowAsWritten() throws {
        let chats = try items().profiles[0].chats
        let moved = try #require(chats.first { $0.key.hasPrefix("73aa") })
        #expect(moved.status == .unknown("being_moved"))
        #expect(moved.status.title == "being_moved")
        #expect(!moved.status.isKnown)
        #expect(moved.holding(Self.b)?.state == .other("archived"))
        // Without a title the start of the key shows.
        #expect(moved.name == "73aa11bb")

        let retries = try #require(chats.first { $0.title == "Webhook retries" })
        #expect(retries.holding(Self.b)?.state == .unreadable)
        #expect(retries.waits == [.unknown("new_reason")])
        #expect(SyncItems.Holding.State(rawValue: "unknown") == .unreadable)
    }

    @Test func aProfileThatCouldNotBeReadSaysWhy() throws {
        let items = try items()
        let side = try #require(items.profiles.first { $0.name == "side" })
        #expect(side.error == "the list of 9eee66ff cannot be read")
        #expect(side.chats.isEmpty && side.tasks.isEmpty && side.environments.isEmpty)
        #expect(side.accounts == [Self.b, Self.c])
        #expect(items.unreadProfiles.map(\.name) == ["side"])
    }

    @Test func theStatusWords() {
        let statuses: [SyncItems.Status] = [.inSync, .ready, .waits, .toDecide, .keptApart, .leftAlone]
        #expect(statuses.map(\.title) == ["In sync", "Ready", "Waits", "To decide", "Kept apart", "Left alone"])
        #expect(statuses.map(\.rawValue) == ["in_sync", "ready", "waits", "to_decide", "kept_apart", "left_alone"])
    }

    @Test func theCommandReadsEveryProfileOrOne() {
        #expect(CLI.syncItems().argv == ["--json", "claude", "sync", "items"])
        #expect(CLI.syncItems(profile: "work").argv == ["--json", "claude", "sync", "items", "--", "work"])
    }

    // MARK: - Filters

    @Test func theFiltersShowWhatNeedsTheUserFirst() throws {
        let chats = try items().profiles[0].chats
        #expect(SyncItemFilter.allCases.map(\.title) == ["All", "To decide", "Waiting"])
        #expect(SyncItemFilter.all.rows(chats).map(\.name) == [
            "Refactor invoice export", "Plan the release", "Fix flaky cart test", "Webhook retries", "73aa11bb", "Design tokens audit",
        ])
        #expect(SyncItemFilter.toDecide.rows(chats).map(\.name) == ["Refactor invoice export"])
        #expect(SyncItemFilter.waiting.rows(chats).map(\.name) == ["Plan the release", "Fix flaky cart test", "Webhook retries"])
        #expect(SyncItemFilter.waiting.rows([]).isEmpty)
    }

    @Test func aFilterWithNothingInItSaysSo() {
        #expect(SyncItemFilter.waiting.emptyTitle(.chats) == "Nothing waits")
        #expect(SyncItemFilter.waiting.emptyText(.chats) == "Every chat is written where it belongs.")
        #expect(SyncItemFilter.all.emptyTitle(.tasks) == "No scheduled tasks")
        #expect(SyncItemFilter.all.emptyText(.environments) == "Save one in the Code tab of the Claude app and it shows up here.")
        #expect(SyncItemFilter.toDecide.emptyTitle(.environments) == "Nothing to decide")
    }

    // MARK: - Waiting banners

    @Test func theWaitingBannersFollowTheReason() throws {
        let chats = try items().profiles[0].chats
        let notices = SyncWaitNotice.all(chats, part: .chats) { reason in
            reason == .appOpen ? "Acme team" : (reason == .chatHeld ? "Work" : nil)
        }
        #expect(notices.map(\.title) == [
            "2 chats wait for the Claude app",
            "1 chat waits: the Claude app still holds it",
            "1 chat waits for the Claude app",
        ])
        #expect(notices[0].text == "The Claude app has Acme team open. Its chats are written when you switch to another organization or quit the app.")
        #expect(notices[1].text == "It was at work when you switched organization. It is written once the app is quit, or has gone back to Work and away again.")
        // A reason this app does not know waits for the Claude app, without the raw word.
        #expect(notices[2].text == "")
        #expect(SyncWaitNotice.make(.unknown("new_reason"), part: .tasks, count: 1, accounts: nil).statusText == "Waits for the Claude app.")
        #expect(SyncWaitNotice.make(.appOpen, part: .chats, count: 1, accounts: "Work").statusText
            == "The Claude app has Work open. Its chats are written when you switch to another organization or quit the app.")

        let log = SyncWaitNotice.make(.logIncomplete, part: .chats, count: 2, accounts: nil)
        #expect(log.title == "2 chats wait until the Claude app is quit once")
        #expect(log.text == "Chatkeep cannot tell which organization the app has open. Quit the Claude app once and they are written.")

        let task = SyncWaitNotice.make(.appOpen, part: .tasks, count: 1, accounts: "Acme team")
        #expect(task.title == "1 scheduled task waits for the Claude app")
        #expect(task.text == "The Claude app has Acme team open and would write its own list back. The task is written when you switch to another organization or quit the app.")

        let environments = SyncWaitNotice.all(try items().profiles[0].environments, part: .environments) { _ in nil }
        #expect(environments == [SyncWaitNotice(
            title: "1 environment change waits until the Claude app is quit",
            text: "Environments change only while the Claude app is quit. Chatkeep makes a backup first."
        )])
    }

    // MARK: - Schedules

    @Test func aScheduleInWords() {
        let utc = TimeZone(identifier: "UTC")!
        let en = Locale(identifier: "en_US")
        func words(_ cron: String) -> String? {
            SyncItems.Schedule(cron: cron).words(timeZone: utc, locale: en)
        }
        #expect(words("0 12 * * *") == "Every day at 12:00")
        #expect(words("30 8 * * 1-5") == "Weekdays at 08:30")
        #expect(words("0 9 * * 1") == "Mondays at 09:00")
        #expect(words("0 10 1 * *") == "Day 1 of the month at 10:00")
        #expect(SyncItems.Schedule(cron: "0 12 * * *").customTiming(timeZone: utc, locale: en) == nil)
        // What the words do not cover is a custom schedule; the raw timing goes in the tooltip.
        #expect(words("*/15 * * * *") == "Custom schedule")
        #expect(words("0 9 1 6 *") == "Custom schedule")
        #expect(SyncItems.Schedule(cron: "0 9 1 6 *").customTiming(timeZone: utc, locale: en) == "0 9 1 6 *")
        #expect(SyncItems.Schedule().words() == nil)
        let once = SyncItems.Schedule(fireAt: Date(timeIntervalSince1970: 1_796_202_000))
        #expect(once.words(timeZone: utc, locale: en)?.hasPrefix("Once, on ") == true)
    }

    // MARK: - The Claude app

    @Test func theAccountsListSaysWhatTheAppHasOpen() throws {
        let list = try #require(try Fixture.decode("claude-accounts-ls-app", as: AccountList.self).data)
        #expect(list.app == AccountList.App(running: true, open: Self.a, openKnown: true))
        #expect(list.accounts.count == 1)
        // A tool from before it said what the app has open writes no `app`.
        let old = try #require(try Fixture.decode("claude-accounts-ls", as: AccountList.self).data)
        #expect(old.app == nil)
    }
}
