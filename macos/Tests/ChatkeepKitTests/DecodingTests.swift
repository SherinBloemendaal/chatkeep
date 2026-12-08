@testable import ChatkeepKit
import Foundation
import Testing

/// Every example of docs/json.md, copied into Fixtures, decoded into the app's models.
enum Fixture {
    static func data(_ name: String) throws -> Data {
        let url = try #require(Bundle.module.url(forResource: name, withExtension: "json", subdirectory: "Fixtures"))
        return try Data(contentsOf: url)
    }

    static func decode<Payload: ResultPayload>(_ name: String, as payload: Payload.Type) throws -> Response<Payload> {
        try EnvelopeDecoder.decode(data(name), as: payload)
    }
}

/// Accepts any `data`, for the envelope examples whose data is left empty.
struct AnyPayload: ResultPayload {
    init(from decoder: any Decoder, tool: Tool?) throws {}
}

private func date(_ text: String) -> Date {
    ISO8601DateFormatter().date(from: text)!
}

struct DecodingTests {
    @Test func envelopeKeepsTheToolOrderAndTheDryRunFlag() throws {
        let response = try Fixture.decode("envelope-success", as: AnyPayload.self)

        #expect(response.command == "ls")
        #expect(response.dryRun == false)
        #expect(response.results.map(\.tool) == [.claude, .cursor])
    }

    @Test func projectDetailsOfBothTools() throws {
        let response = try Fixture.decode("ls-detail", as: ProjectDetails.self)

        let claude = try #require(response.data(for: .claude))
        #expect(claude.indexAsOf == nil)
        let claudeDetail = try #require(claude.details.first)
        #expect(claudeDetail.project.projectID == "-Users-me-projects-resolved-api")
        #expect(claudeDetail.project.tool == .claude)
        #expect(claudeDetail.project.sizeBytes == 439_708_356)
        #expect(claudeDetail.project.memoryFiles == 17)
        #expect(claudeDetail.project.archived == nil)
        #expect(claudeDetail.project.destination == .present)
        #expect(claudeDetail.lastActive == date("2026-10-27T23:22:02Z"))
        #expect(claudeDetail.project.lastActive == claudeDetail.lastActive)
        #expect(claudeDetail.project.kind == .project)
        let session = try #require(claudeDetail.chats.first)
        #expect(session.title == "Fix login redirect")
        #expect(session.createdAt == nil)
        #expect(session.tokens?.cacheRead == 28_345_607)
        #expect(session.tokens?.context == nil)
        #expect(session.subagents == 8)
        #expect(session.sizeBytes == 10_830_749)
        #expect(session.transcript?.hasSuffix(".jsonl") == true)

        let cursor = try #require(response.data(for: .cursor))
        #expect(cursor.indexAsOf == date("2026-10-27T23:21:38Z"))
        let workspace = try #require(cursor.details.first?.project)
        #expect(workspace.projectID == "0fe570bb46aa058cdd9bdfcf83698bfb")
        #expect(workspace.profileLabel == "default")
        #expect(workspace.archived == 0)
        #expect(workspace.memoryFiles == nil)
        #expect(workspace.id == workspace.storageDir)
        #expect(workspace.kind == .folder)
        #expect(workspace.lastActive == date("2026-09-24T13:33:37Z"))
        let chat = try #require(cursor.details.first?.chats.first)
        #expect(chat.archived == false)
        #expect(chat.model == "grok-4.7")
        #expect(chat.tokens?.context == 156_861)
        #expect(chat.costCents == 0)
        #expect(chat.cwd == nil)
    }

    @Test func statsPickTheShapeByTool() throws {
        let response = try Fixture.decode("stats", as: Stats.self)

        let claude = try #require(response.data(for: .claude)?.claude)
        #expect(claude.projects == 40)
        #expect(claude.subagentTokens.cacheRead == 18_135_669_495)
        #expect(claude.perMonth == [ClaudeStats.Month(month: "2026-09", sessions: 5)])
        #expect(claude.largest.first?.sizeBytes == 659_715_219)

        let cursor = try #require(response.data(for: .cursor)?.cursor)
        #expect(cursor.installations == 8)
        #expect(cursor.profiles.first?.globalDbBytes == 34_357_874_688)
        #expect(cursor.usage.contextTokens == 1_620_491_356)
        #expect(cursor.busiest.first?.kind == .codeWorkspace)
        #expect(cursor.globalDbBytes == 158_142_390_272)
        #expect(cursor.workspaceDbs.first?.bytes == 19_136_512)
        #expect(response.data(for: .cursor)?.claude == nil)
    }

    @Test func history() throws {
        let response = try Fixture.decode("history", as: History.self)

        #expect(response.results.first?.tool == nil)
        let history = try #require(response.data)
        #expect(history.path == "/Users/me/.chatkeep/history.jsonl")
        #expect(history.unreadable == 0)
        let entry = try #require(history.entries.first)
        #expect(entry.at == date("2026-09-24T10:04:28Z"))
        #expect(entry.command == "mv")
        #expect(entry.outcome == .ok)
        #expect(entry.durationMs == 162)
    }

    @Test func queueListAndAdd() throws {
        let list = try #require(try Fixture.decode("queue-list", as: QueueList.self).data)
        let failed = try #require(list.entries.first)
        #expect(failed.status == .failed)
        #expect(failed.position == nil)
        #expect(failed.tool == .cursor)
        #expect(failed.profile == "resolved")
        #expect(failed.canRetry)
        #expect(failed.lastError?.contains("rolled back") == true)
        #expect(list.pendingCount == 0)

        let added = try #require(try Fixture.decode("queue-add", as: QueueAdded.self).data)
        #expect(added.entry.position == 1)
        #expect(added.entry.status == .pending)
        #expect(added.entry.argv == ["mv", "-y", "/Users/me/old/app", "/Users/me/new/app"])
        #expect(added.entry.tool == nil)
    }

    @Test func cursorCache() throws {
        let stats = try #require(try Fixture.decode("cursor-cache-stats", as: CursorCacheStats.self).data)
        #expect(stats.sizeBytes == 7_409_664)
        #expect(stats.refresh == nil)
        let install = try #require(stats.installs.first)
        #expect(install.scanDurationMs == 77)
        #expect(install.dirtyAt == nil)
        #expect(install.stale?.reasons == ["global db changed"])

        let preview = try Fixture.decode("cursor-cache-scan-preview", as: CursorCacheCheck.self)
        #expect(preview.dryRun)
        #expect(preview.data?.installs.first?.staleSources == 1)

        let scan = try #require(try Fixture.decode("cursor-cache-scan", as: CursorScan.self).data)
        #expect(scan.full == false)
        #expect(scan.durationMs == 86)
        #expect(scan.installs.first?.chatsRead == 2)
    }

    @Test func claudeCacheStats() throws {
        let stats = try #require(try Fixture.decode("claude-cache-stats", as: ClaudeCacheStats.self).data)
        #expect(stats.enabled)
        #expect(stats.transcripts == 851)
        #expect(stats.refreshedAt == date("2026-10-27T23:22:04Z"))
    }

    @Test func accountsAndDoctor() throws {
        let accounts = try #require(try Fixture.decode("claude-accounts-ls", as: AccountList.self).data)
        let account = try #require(accounts.accounts.first)
        #expect(account.label == "31aa22bb")
        #expect(account.name == nil)
        #expect(account.onDisk == 79)
        #expect(account.signedIn == false)
        #expect(account.id == account.member)

        let doctor = try #require(try Fixture.decode("claude-accounts-doctor", as: AccountsDoctor.self).data)
        #expect(doctor.desktopApp)
        #expect(doctor.desktop?.organizations.count == 1)
        #expect(doctor.login?.organizationName == "Example Organization")
        #expect(doctor.session?.organizationName == nil)
        #expect(doctor.staleCaches == 7)
        #expect(doctor.findings.map(\.level) == [.ok, .hint])
        #expect(doctor.desktop?.fullName == "Sam Example")
        #expect(doctor.desktop?.organizationNames == ["Example Organization"])
        let stored = try #require(doctor.appStorage?.first)
        #expect(stored.email == "me@example.com")
        #expect(stored.fullName == "Sam Example")
        #expect(stored.organizations.map(\.name) == ["Example Organization"])
    }

    @Test("The names the tool learned of a person and an organization are read")
    func namesOfAccounts() throws {
        let row = """
        {"account": "a", "label": "me@work.test", "name": null, "email": "me@work.test", "full_name": "Sam Example",
         "organization": "o", "organization_name": "Acme", "member": "a/o", "chats": 1, "on_disk": 1,
         "signed_in": true, "dir": "/tmp/a"}
        """
        let decoder = JSONDecoder()
        decoder.keyDecodingStrategy = .convertFromSnakeCase
        let account = try decoder.decode(Account.self, from: Data(row.utf8))
        #expect(account.fullName == "Sam Example")
        #expect(account.organizationName == "Acme")

        // A tool from before the names: the fields are missing, not null.
        let older = """
        {"account": "a", "label": "a", "name": null, "email": null, "organization": "o", "member": "a/o",
         "chats": 1, "on_disk": 1, "signed_in": true, "dir": "/tmp/a"}
        """
        let before = try decoder.decode(Account.self, from: Data(older.utf8))
        #expect(before.fullName == nil)
        #expect(before.organizationName == nil)
        let doctor = """
        {"desktop_app": true, "desktop": {"account": "a", "label": "a", "name": null, "email": null, "organizations": ["o"]},
         "session": null, "login": null, "claude_command": null, "stale_caches": 0, "findings": []}
        """
        let checkup = try decoder.decode(AccountsDoctor.self, from: Data(doctor.utf8))
        #expect(checkup.appStorage == nil)
        #expect(checkup.desktop?.organizationNames == nil)
    }

    @Test func syncProfilesLogAndAutoStatus() throws {
        let profiles = try #require(try Fixture.decode("claude-sync-profiles", as: SyncProfiles.self).data)
        #expect(profiles.profiles.map(\.name) == ["main"])
        #expect(profiles.profiles.first?.accounts.first?.organization == "d60c0c0c-0000-4000-8000-0000000000d6")
        #expect(profiles.auto.state == .stopped)

        let log = try #require(try Fixture.decode("claude-sync-log", as: SyncLog.self).data)
        let entry = try #require(log.entries.first)
        #expect(entry.action == .update)
        #expect(entry.source == .watch)
        #expect(entry.changed == ["lastActivityAt"])
        #expect(entry.times == 1)
        #expect(entry.kind == .chat)
        let task = try #require(log.entries.last)
        #expect(log.entries.count == 2)
        #expect(task.kind == .task)
        #expect(task.chat == "task:dagelijkse-mailronde")
        #expect(task.action == .add)
        #expect(task.changed.isEmpty)

        // A tool from before environments: no conflicts, no environment summary.
        let pending = try #require(try Fixture.decode("claude-sync-pending", as: SyncPending.self).data)
        #expect(pending.count == 3)
        #expect(pending.profiles.allSatisfy { $0.conflicts.isEmpty })
        // Nor does it tell what waits for the desktop app: that is nothing, not an error.
        #expect(pending.profiles.allSatisfy { $0.waiting.isEmpty })
        #expect(SyncPending.waitingSentences(pending.profiles.flatMap(\.waiting)).isEmpty)
        let waiting = try #require(pending.profiles.first?.chats)
        #expect(waiting.map(\.isTask) == [false, false, true])
        #expect(waiting.map(\.kind) == [.chat, nil, .task])
        #expect(waiting.allSatisfy { !$0.isEnvironment && $0.environment == nil })
        #expect(waiting.last?.id == "task:dagelijkse-mailronde")
        #expect(SyncPending.counted(waiting) == "2 chats and 1 scheduled task")
        #expect(SyncPending.counted([waiting[2]]) == "1 scheduled task")
        #expect(SyncPending.counted(Array(waiting.prefix(2))) == "2 chats")
        #expect(SyncPending.deletedTitle(waiting) == "Deleted Chats and Tasks")
        #expect(SyncPending.deletedTitle([waiting[2]]) == "Deleted Scheduled Tasks")
        #expect(SyncPending.deletedTitle(Array(waiting.prefix(2))) == "Deleted Chats")
        #expect(pending.profiles.map(\.name) == ["main", "broken"])
        #expect(pending.profiles.last?.error == "sync profile broken: account 5c91aa07/org has no chat list on this machine")
        let chat = try #require(pending.profiles.first?.chats.first)
        #expect(chat.title == "Plan the release")
        #expect(chat.deletedIn == ["9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a"])
        #expect(chat.listedIn == ["1d2c3b4a-0000-4000-8000-000000000001/d60c0c0c-0000-4000-8000-0000000000d6"])
        #expect(chat.removeWaits == false)
        #expect(pending.profiles.first?.chats[1].title == nil)
        #expect(pending.profiles.first?.chats[1].removeWaits == true)

        let status = try #require(try Fixture.decode("claude-sync-auto-status", as: AutoSyncStatus.self).data)
        #expect(status.installed)
        #expect(status.running == false)
        #expect(status.logPath == "/Users/me/.chatkeep/sync-log.jsonl")
    }

    @Test func syncPendingWithEnvironments() throws {
        let pending = try #require(try Fixture.decode("claude-sync-pending-environments", as: SyncPending.self).data)
        #expect(pending.profiles.map(\.name) == ["everything", "side-projects", "broken"])
        #expect(pending.profiles.map(\.count) == [5, 1, 0])
        #expect(pending.count == 6)

        let everything = pending.profiles[0]
        // What waits for the desktop app needs no decision, so it is not counted as one.
        #expect(everything.waiting.map(\.reason) == [.appOpen, .chatHeld, .environments])
        #expect(everything.waiting.map(\.changes) == [12, 1, 2])
        #expect(everything.waiting[0].account == "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a")
        #expect(SyncPending.waitingSentences(everything.waiting) == [
            "12 changes wait until the Claude app is quit or switched to another organization",
            "1 change waits until the Claude app is quit, or has gone back to the organization it left and away again: it still holds that chat from there",
            "2 environment changes wait until the Claude app is quit",
        ])
        #expect(SyncPending.waitingSentences([everything.waiting[0], everything.waiting[0]])
            == ["24 changes wait until the Claude app is quit or switched to another organization"])
        // A reason from a newer tool is kept as it was written, and still said.
        #expect(pending.profiles[1].waiting.map(\.reason) == [.unknown("a_newer_reason"), .logIncomplete])
        #expect(SyncPending.waitingSentences(pending.profiles[1].waiting) == [
            "4 changes wait: the log of the Claude app does not go back to when the app started, so chatkeep cannot tell which chats the app still holds; quit the Claude app once",
            "3 changes wait for the Claude app",
        ])
        #expect(pending.profiles[2].waiting.isEmpty)
        #expect(everything.chats.map(\.kind) == [.chat, .chat, .task, .environment])
        #expect(everything.chats.map(\.isEnvironment) == [false, false, false, true])
        #expect(everything.chats.allSatisfy { $0.isEnvironment == ($0.environment != nil) })
        #expect(SyncPending.counted(everything.chats, conflicts: everything.conflicts) == "2 chats, 1 scheduled task and 2 environments")
        #expect(SyncPending.deletedTitle(everything.chats, conflicts: everything.conflicts) == "Deleted Items")
        #expect(SyncPending.counted(pending.profiles.flatMap(\.chats), conflicts: pending.profiles.flatMap(\.conflicts))
            == "2 chats, 1 scheduled task and 3 environments")

        let deleted = everything.chats[3]
        #expect(deleted.id == "env:api + frontend")
        #expect(deleted.removeWaits)
        let summary = try #require(deleted.environment)
        #expect(summary.name == "api + frontend")
        #expect(summary.target == "local")
        #expect(summary.cwd == "/Users/me/projects/resolved/api")
        #expect(summary.folders == ["/Users/me/projects/resolved/frontend"])
        #expect(summary.folderSettings.isEmpty)
        #expect(summary.model == "claude-opus-5-5")
        #expect(summary.effort == "high")
        #expect(summary.worktree == true)
        #expect(summary.fastMode == nil)
        #expect(summary.lastUsed == date("2026-11-23T08:30:00Z"))
        #expect(summary.brief == "Opus 5.5, high effort, 2 folders")

        let conflict = try #require(everything.conflicts.first)
        #expect(conflict.id == "env:infra review")
        #expect(conflict.kind == .environment)
        #expect(conflict.title == "Infra review")
        #expect(conflict.agreedBefore == false)
        #expect(conflict.waits == false)
        #expect(conflict.differs == [.folders, .model, .folderSettings])
        #expect(conflict.differences == "folders, model and folder settings")
        #expect(conflict.alsoChanges == ["infra hotfix", "Infra docs"])
        #expect(conflict.versions.map(\.accounts) == [
            ["9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a"],
            ["1d2c3b4a-0000-4000-8000-000000000001/d60c0c0c-0000-4000-8000-0000000000d6"],
        ])
        #expect(conflict.versions.map(\.environment.lastUsed) == [date("2026-11-30T09:12:00Z"), date("2026-11-09T16:40:00Z")])
        #expect(conflict.versions.map(\.environment.model) == ["claude-opus-5-5", "claude-sonnet-5-5"])
        // Folder paths are keys of the JSON object: the snake_case key conversion must leave
        // their underscores and capitals alone.
        let work = conflict.versions[0].environment
        #expect(work.folderSettings.keys.sorted() == ["/Users/me/projects/My_Infra_Docs", "/Users/me/projects/infra"])
        #expect(work.folderSettings["/Users/me/projects/My_Infra_Docs"] == EnvironmentSummary.FolderSetting(worktree: true, branch: "main"))
        #expect(work.folderSettings["/Users/me/projects/infra"] == EnvironmentSummary.FolderSetting(worktree: nil, branch: nil))
        #expect(work.fastMode == true)
        #expect(work.folderCount == 2)
        #expect(conflict.versions[1].environment.folderCount == 1)

        // A profile where only an environment differs, while the app is open.
        let sideProjects = pending.profiles[1]
        #expect(sideProjects.chats.isEmpty)
        let waiting = try #require(sideProjects.conflicts.first)
        #expect(waiting.waits)
        // A tool from before `also_changes` writes no such key.
        #expect(waiting.alsoChanges.isEmpty)
        #expect(waiting.alsoChangesTitle == nil)
        #expect(waiting.agreedBefore)
        #expect(waiting.differs == [.name, .other, .unknown("sandbox_mode")])
        #expect(waiting.differences == "name, other settings and sandbox mode")
        #expect(waiting.versions.map(\.environment.name) == ["Sandbox", "sandbox"])
        let empty = waiting.versions[0].environment
        #expect(empty.target == nil && empty.cwd == nil && empty.model == nil && empty.effort == nil)
        #expect(empty.worktree == nil && empty.fastMode == nil && empty.lastUsed == nil)
        #expect(empty.folderCount == 0)
        #expect(empty.brief == "")
        #expect(SyncPending.counted(sideProjects.chats, conflicts: sideProjects.conflicts) == "1 environment")

        #expect(pending.profiles[2].error != nil)
        #expect(pending.profiles[2].conflicts.isEmpty)
    }

    @Test func syncLogWithEnvironments() throws {
        let log = try #require(try Fixture.decode("claude-sync-log-environments", as: SyncLog.self).data)
        #expect(log.entries.map(\.action) == [.note, .note, .add, .update, .keep, .note, .remove])
        #expect(log.entries.map(\.kind) == [.environment, nil, .environment, .environment, .environment, .task, .chat])
        // A note shows a kind only when it names one; every other entry has one.
        #expect(log.entries.map(\.shownKind) == [.environment, nil, .environment, .environment, .environment, .task, .chat])

        let renamed = log.entries[3]
        #expect(renamed.chat == "env:api + frontend")
        #expect(renamed.title == "API + frontend")
        #expect(renamed.changed == ["name"])
        #expect(log.entries[2].times == 2)
        #expect(log.entries[0].title == "\u{201C}api + frontend\u{201D} differs between accounts. Open Sync Now to choose.")
    }

    @Test func version() throws {
        let response = try Fixture.decode("version", as: VersionInfo.self)
        #expect(response.command == "version")
        #expect(response.data?.version == "1.2.0")
    }

    @Test func bareReport() throws {
        let report = try JSONDecoder.chatkeep.decode(Report.self, from: Fixture.data("report"))
        #expect(report.title == "Move")
        #expect(report.skipped == ["9602d48d5e4595972fd32e1bb8f58cf0"])
        #expect(report.isEmpty == false)
    }

    @Test func movePreview() throws {
        let response = try Fixture.decode("mv-preview", as: Report.self)
        #expect(response.dryRun)
        #expect(response.data(for: .cursor)?.warnings.first?.hasPrefix("skipped") == true)
        #expect(response.data?.applied.isEmpty == true)
    }

    @Test func splitPreviewCarriesThePlanPerChat() throws {
        let response = try Fixture.decode("split-preview", as: SplitReport.self)
        let split = try #require(response.data(for: .cursor))
        #expect(split.report.title == "Split")
        #expect(split.report.applied.count == 5)
        #expect(split.chats.map(\.id) == [
            "aaaaaaaa-0000-4000-8000-000000000001",
            "bbbbbbbb-0000-4000-8000-000000000002",
            "cccccccc-0000-4000-8000-000000000003",
        ])
        #expect(split.chats[0].suggested == ["/Users/me/mono/api"])
        #expect(split.chats[2].suggested.isEmpty)
        #expect(split.chats[2].targets.isEmpty)
    }

    @Test func queueExecutePreview() throws {
        let execution = try #require(try Fixture.decode("queue-execute-preview", as: QueueExecution.self).data)
        #expect(execution.report.title == "Queue execute")
        let entry = try #require(execution.entries.first)
        #expect(entry.plan == .ok)
        #expect(entry.status == .planned)
        #expect(entry.results.isEmpty)
    }

    @Test func autoSyncReportHoldsTheStatusAfterwards() throws {
        let document = Data("""
        {"ok":true,"command":"claude sync auto off","dry_run":false,"results":[{"tool":"claude","data":{"title":"Background sync off","warnings":[],"skipped":["background sync was not on"],"applied":[],"rewritten_keys":[],"auto":{"state":"off","installed":false,"running":false,"log_path":"/Users/me/.chatkeep/sync-log.jsonl"}}}]}
        """.utf8)
        let report = try #require(try EnvelopeDecoder.decode(document, as: AutoSyncReport.self).data)
        #expect(report.report.skipped == ["background sync was not on"])
        #expect(report.auto.state == .off)
    }

    @Test func entryReportsOfAnExecutedQueueKeepTheirDryRunFlag() throws {
        let document = Data("""
        {"ok":true,"command":"queue execute","dry_run":false,"results":[{"tool":null,"data":{"title":"Queue execute","warnings":[],"skipped":[],"applied":["b970b2f4 mv -y /a /b"],"rewritten_keys":[],"entries":[{"id":"b970b2f4","argv":["mv","-y","/a","/b"],"command":"mv -y /a /b","plan":"ok","plan_warnings":[],"plan_error":null,"status":"done","error":null,"results":[{"title":"Move","warnings":[],"skipped":[],"applied":["move /a -> /b"],"rewritten_keys":["k"],"dry_run":false}]}]}}]}
        """.utf8)
        let entry = try #require(try EnvelopeDecoder.decode(document, as: QueueExecution.self).data?.entries.first)
        #expect(entry.status == .done)
        #expect(entry.results.first?.dryRun == false)
        #expect(entry.results.first?.report.rewrittenKeys == ["k"])
    }
}
