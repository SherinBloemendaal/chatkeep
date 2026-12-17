@testable import ChatkeepKit
import Foundation
import Testing

private func decode<Payload: ResultPayload>(_ json: String, as payload: Payload.Type) throws -> Response<Payload> {
    try EnvelopeDecoder.decode(Data(json.utf8), as: payload)
}

/// One result of `command` with `data`, as the tool writes it.
private func envelope(_ command: String, dryRun: Bool = false, data: String) -> String {
    """
    {"ok": true, "command": "\(command)", "dry_run": \(dryRun), "results": [{"tool": "claude", "data": \(data)}]}
    """
}

/// What `claude sync items` added after the screens were made, the filter in the toolbar, and
/// Restore Backup on the Environments screen.
struct ToolbarAndRestoreTests {
    private static let a = "31aa22bb-0000-4000-8000-000000000031/d60c0c0c-0000-4000-8000-0000000000d6"
    private static let b = "5d2c8e11-0b7a-4c3e-9a51-6a1f1f0c2b77/77c1d9a2-51f0-4a3b-8e0d-2f1b6d3c9a10"

    // MARK: - claude sync items

    @Test func anEnvironmentSaysWhichNameItHadBeforeItWasRenamed() throws {
        let items = try #require(try Fixture.decode("claude-sync-items", as: SyncItems.self).data)
        let work = items.profiles[0]
        #expect(work.environmentsError == nil)
        let api = try #require(work.environments.first { $0.key == "env:api" })
        #expect(api.renamedFrom == "env:api server")
        #expect(api.previousName == "api server")
        for item in work.environments where item.key != "env:api" {
            #expect(item.renamedFrom == nil && item.previousName == nil)
        }
        // A key without the `env:` start shows as it is; an empty one is no rename.
        var other = api
        other.renamedFrom = "infra"
        #expect(other.previousName == "infra")
        other.renamedFrom = ""
        #expect(other.previousName == nil)
    }

    /// While the Claude app's store of environments cannot be read, the environments of a
    /// profile say why, and its chats and scheduled tasks still show.
    @Test func environmentsThatCannotBeReadLeaveTheOtherPartsAlone() throws {
        let data = """
        {"profiles": [{
          "name": "work",
          "error": null,
          "accounts": ["\(Self.a)", "\(Self.b)"],
          "chats": [{"kind": "chat", "key": "70aa", "title": "Plan", "status": "in_sync", "waits": [], "changed_at": null,
                     "accounts": [{"account": "\(Self.a)", "state": "listed"}, {"account": "\(Self.b)", "state": "listed"}],
                     "folder": null}],
          "tasks": [],
          "environments": [],
          "environments_error": "the app's page storage is in a form chatkeep does not know"
        }]}
        """
        let items = try #require(try decode(envelope("claude sync items", data: data), as: SyncItems.self).data)
        let work = try #require(items.profiles.first)
        #expect(work.environmentsError == "the app's page storage is in a form chatkeep does not know")
        #expect(work.readError(.environments) == "the app's page storage is in a form chatkeep does not know")
        #expect(work.readError(.chats) == nil)
        #expect(work.readError(.tasks) == nil)
        #expect(work.chats.count == 1)
        // The whole profile is not counted as unread.
        #expect(items.unreadProfiles.isEmpty)

        // A profile that could not be read says so for every part.
        let unread = try #require(try Fixture.decode("claude-sync-items", as: SyncItems.self).data?.profiles.first { $0.name == "side" })
        #expect(unread.readError(.chats) == unread.error && unread.readError(.environments) == unread.error)
    }

    /// An account whose copy of a scheduled task the sync leaves as it is shows as Differs, as
    /// an environment does.
    @Test func aTaskThatDiffersInAnAccountShowsAsDiffers() throws {
        let data = """
        {"profiles": [{
          "name": "work", "error": null, "accounts": ["\(Self.a)", "\(Self.b)"], "chats": [], "environments": [],
          "environments_error": null,
          "tasks": [{"kind": "task", "key": "task:mail", "title": "Morning mail", "status": "left_alone", "waits": [],
                     "changed_at": null,
                     "accounts": [{"account": "\(Self.a)", "state": "listed", "enabled": true, "cloud_linked": false},
                                  {"account": "\(Self.b)", "state": "differs", "enabled": false, "cloud_linked": false}],
                     "schedule": {"cron": "0 8 * * 1-5", "fire_at": null}, "enabled": true, "last_run": null,
                     "imported_from": null}]
        }]}
        """
        let items = try #require(try decode(envelope("claude sync items", data: data), as: SyncItems.self).data)
        let task = try #require(items.profiles.first?.tasks.first)
        #expect(task.holding(Self.b)?.state == .differs)
        let entries = task.entries(members: [Self.a, Self.b]) { $0 == Self.a ? "Work" : "Personal" }
        #expect(entries == [AccountEntry("Work", .has), AccountEntry("Personal", .differs)])
        let tally = AccountTally(entries)
        #expect(tally == .differs(versions: nil))
        #expect(tally.chip == "Differs")
        #expect(tally.spoken == "The accounts hold other versions of it")
    }

    // MARK: - The filter in the toolbar

    @Test func theFilterShowsItsChoiceOnlyWhenItIsNotAll() {
        #expect(SyncItemFilter.all.shownText == nil)
        #expect(SyncItemFilter.toDecide.shownText == "To decide")
        #expect(SyncItemFilter.waiting.shownText == "Waiting")
        #expect(ActivityFilter.all.shownText == nil)
        #expect(ActivityFilter.part(.connectors).shownText == "Connectors")
        #expect(ActivityFilter.part(.tasks).shownText == "Scheduled tasks")
        #expect(ActivityFilter.allCases.map(\.title) == ["All", "Chats", "Scheduled tasks", "Environments", "Connectors", "Plugins"])
        // VoiceOver and the tooltip always name the choice, All too.
        #expect(SyncItemFilter.all.spoken == "Show: All")
        #expect(ActivityFilter.part(.plugins).spoken == "Show: Plugins")
    }

    // MARK: - Restore Backup

    @Test func theRestoreCommandPreviewsFirst() {
        let command = CLI.restoreEnvironments()
        #expect(command.command(.preview).argv == ["--json", "claude", "sync", "restore-environments", "-n"])
        #expect(command.command(.apply).argv == ["--json", "claude", "sync", "restore-environments", "-y"])
        #expect(!command.command(.preview).changesData)
        #expect(command.command(.apply).changesData)
    }

    @Test func theRestoreReportSaysWhichBackupItTakes() throws {
        let data = """
        {"title": "Restore environments (Claude Code)", "warnings": [], "skipped": [],
         "applied": ["put all page storage of the Claude app, of every account, back to how it was on 2026-11-30 18:26 (2 hours ago)"],
         "rewritten_keys": [],
         "backup": {"path": "/Users/me/.chatkeep/backups/environments/20261130T172634.657Z",
                    "taken_at": "2026-11-30T17:26:34Z", "kept_path": null}}
        """
        let restore = try #require(try decode(envelope("claude sync restore-environments", dryRun: true, data: data), as: EnvironmentRestore.self).data)
        #expect(restore.report.title == "Restore environments (Claude Code)")
        #expect(restore.report.applied.count == 1)
        let backup = try #require(restore.backup)
        #expect(backup.path == "/Users/me/.chatkeep/backups/environments/20261130T172634.657Z")
        #expect(backup.takenAt == Date(timeIntervalSince1970: 1_796_059_594))
        #expect(backup.keptPath == nil)
    }

    @Test func aRefusalIsToldInPlainWords() {
        func refusal(_ message: String, reason: String?) -> EnvironmentRestoreRefusal {
            EnvironmentRestoreRefusal(ChatkeepError(kind: .failed, message: message, reason: reason))
        }
        #expect(refusal("The Claude desktop app is running (pid 4242). Quit it first.", reason: "app_running") == .appRunning)
        #expect(refusal("There is no backup of the saved environments to put back.", reason: "no_backup") == .noBackup)
        #expect(refusal("The Claude desktop app has no saved environments on this computer.", reason: "no_environments") == .noEnvironments)
        // The sentence alone no longer decides: without a reason the tool's own message shows.
        #expect(refusal("The Claude desktop app is running (pid 4242). Quit it first.", reason: nil) == .other)
        #expect(refusal("Another program has the app's page storage open (pid 7). Quit it first.", reason: nil) == .other)
        #expect(EnvironmentRestoreRefusal.appRunning.words?.title == "Quit the Claude app first")
        #expect(EnvironmentRestoreRefusal.appRunning.words?.text == "Environments change only while the Claude app is quit.")
        #expect(EnvironmentRestoreRefusal.noBackup.words?.title == "There is no backup yet")
        #expect(EnvironmentRestoreRefusal.other.words == nil)
    }

    /// Without the time of the backup the sheet cannot say what goes back, so Restore stays off.
    @Test func restoreNeedsTheTimeOfTheBackup() {
        let dated = EnvironmentRestore.Backup(path: "/b/1", takenAt: Date(timeIntervalSince1970: 1_796_202_000))
        #expect(EnvironmentRestoreAvailability.restoreProblem(backup: dated) == nil)
        #expect(EnvironmentRestoreAvailability.restoreProblem(backup: EnvironmentRestore.Backup(path: "/b/1"))
            == "Chatkeep cannot tell when this backup was made, so it cannot say what you would go back to.")
        #expect(EnvironmentRestoreAvailability.restoreProblem(backup: nil)
            == "Chatkeep cannot tell when this backup was made, so it cannot say what you would go back to.")
    }

    @Test func restoreBackupIsOffOnlyWhileTheClaudeAppIsKnownToRun() {
        #expect(EnvironmentRestoreAvailability.problem(app: AccountList.App(running: true, openKnown: false))
            == "Quit the Claude app first. Environments can only be restored while it is quit.")
        #expect(EnvironmentRestoreAvailability.problem(app: AccountList.App(running: false, openKnown: true)) == nil)
        // Not read yet, or a tool from before it said: the sheet finds out when it opens.
        #expect(EnvironmentRestoreAvailability.problem(app: nil) == nil)
    }
}
