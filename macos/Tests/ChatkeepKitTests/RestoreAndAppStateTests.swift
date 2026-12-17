@testable import ChatkeepKit
import Foundation
import Testing

/// Expects that a call started no run. When it did, the test fails here, and the run is awaited
/// so the calls checked after it are complete: a check of the recorded calls never passes only
/// because a subprocess had not finished yet.
private func expectNoRun(_ task: Task<Void, Never>?, sourceLocation: SourceLocation = #_sourceLocation) async {
    #expect(task == nil, "a run was started", sourceLocation: sourceLocation)
    await task?.value
}

/// A stand-in tool for `claude sync restore-environments`. The newest backup is the text of the
/// file `newest`; a dry run names it, and a real run with `--backup` of another one is refused
/// with `backup_changed`, as the tool does. Every run goes to `calls`, one per line.
private struct RestoreTool {
    let folder: URL
    let runner: ChatkeepRunner

    init(newest: String, withID: Bool = true) throws {
        folder = FileManager.default.temporaryDirectory.appending(path: "ChatkeepRestoreTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let tool = folder.appending(path: "chatkeep")
        let calls = folder.appending(path: "calls").path
        let newestFile = folder.appending(path: "newest").path
        let id = withID ? #""id":"'"$newest"'","# : ""
        let script = """
        #!/bin/sh
        printf '%s\\n' "$*" >> '\(calls)'
        newest=$(cat '\(newestFile)')
        asked=""
        dry=no
        previous=""
        for arg in "$@"; do
            [ "$arg" = "-n" ] && dry=yes
            [ "$previous" = "--backup" ] && asked="$arg"
            previous="$arg"
        done
        if [ -n "$asked" ] && [ "$asked" != "$newest" ]; then
            printf '%s\\n' '{"ok":false,"command":"claude sync restore-environments","error":{"kind":"failed","message":"The newest backup is another one now.","hint":null,"queue_args":null,"reason":"backup_changed"},"results":[]}'
            exit 1
        fi
        printf '%s\\n' '{"ok":true,"command":"claude sync restore-environments","dry_run":true,"results":[{"tool":"claude","data":{"title":"Restore environments","warnings":[],"skipped":[],"applied":["put it back"],"rewritten_keys":[],"backup":{\(id)"path":"/b/'"$newest"'","taken_at":"2026-11-30T17:26:34Z","kept_path":null}}}]}'
        """
        try Data(script.utf8).write(to: tool)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        runner = ChatkeepRunner(executable: tool)
        try newestBackup(newest)
    }

    func newestBackup(_ id: String) throws {
        try Data(id.utf8).write(to: folder.appending(path: "newest"))
    }

    var calls: [String] {
        let text = (try? String(contentsOf: folder.appending(path: "calls"), encoding: .utf8)) ?? ""
        return text.split(separator: "\n").map(String.init)
    }

    func remove() {
        try? FileManager.default.removeItem(at: folder)
    }
}

/// Restore backup puts back exactly the backup its preview showed.
@MainActor
struct RestoreBackupFlowTests {
    @Test func theRealRunNamesTheBackupThePreviewShowed() async throws {
        #expect(CLI.restoreEnvironments(backup: "20261130T172634.657Z").command(.apply).argv
            == ["--json", "claude", "sync", "restore-environments", "-y", "--backup", "20261130T172634.657Z"])

        let tool = try RestoreTool(newest: "B1")
        defer { tool.remove() }
        let restore = EnvironmentRestoreFlow()
        await restore.check(with: tool.runner).value
        #expect(restore.backup?.id == "B1")
        #expect(restore.restoreProblem == nil)
        // The preview that shows is the one of that backup, so Restore runs exactly it.
        #expect(tool.calls.last == "--json claude sync restore-environments -n --backup B1")

        await restore.restore(with: tool.runner)?.value
        #expect(tool.calls.last == "--json claude sync restore-environments -y --backup B1")
        #expect(restore.flow.isFinished)
    }

    @Test func aNewerBackupIsShownBeforeItCanBePutBack() async throws {
        let tool = try RestoreTool(newest: "B1")
        defer { tool.remove() }
        let restore = EnvironmentRestoreFlow()
        await restore.check(with: tool.runner).value

        try tool.newestBackup("B2")
        await restore.restore(with: tool.runner)?.value

        #expect(restore.backupChanged)
        #expect(restore.backup?.id == "B2")
        #expect(!restore.flow.isFinished)
        #expect(tool.calls.contains("--json claude sync restore-environments -y --backup B1"))
        #expect(!tool.calls.contains("--json claude sync restore-environments -y --backup B2"))
        #expect(EnvironmentRestoreRefusal.backupChanged.words?.title == "A newer backup was made in the meantime")
        #expect(EnvironmentRestoreRefusal.backupChanged.words?.text == "Look at it again before you put it back.")
    }

    @Test func aDryRunWithoutABackupIDKeepsRestoreOff() async throws {
        let tool = try RestoreTool(newest: "B1", withID: false)
        defer { tool.remove() }
        let restore = EnvironmentRestoreFlow()
        await restore.check(with: tool.runner).value
        #expect(restore.backup?.id == nil)
        #expect(restore.restoreProblem == "This version of the chatkeep tool does not say which backup it would put back. Update it to restore.")
        await expectNoRun(restore.restore(with: tool.runner))
        #expect(tool.calls == ["--json claude sync restore-environments -n"])
    }
}

/// `error.reason`: refusals are sorted by the tool's stable reason, not by its sentence.
struct RefusalReasonTests {
    private func failure(_ reason: String?) throws -> ChatkeepError {
        let reasonJSON = reason.map { #","reason":"\#($0)""# } ?? ""
        let json = #"{"ok":false,"command":"claude sync restore-environments","error":{"kind":"failed","message":"The Claude desktop app is running (pid 4242). Quit it first.","hint":null,"queue_args":null\#(reasonJSON)},"results":[]}"#
        do {
            _ = try EnvelopeDecoder.decode(Data(json.utf8), as: EnvironmentRestore.self)
        } catch {
            return error
        }
        Issue.record("expected an error")
        return ChatkeepError(kind: .failed, message: "")
    }

    @Test func theReasonIsReadFromTheError() throws {
        #expect(try failure("app_running").reason == "app_running")
        #expect(try failure(nil).reason == nil)
        #expect(EnvironmentRestoreRefusal(try failure("app_running")) == .appRunning)
        #expect(EnvironmentRestoreRefusal(try failure("no_backup")) == .noBackup)
        #expect(EnvironmentRestoreRefusal(try failure("no_environments")) == .noEnvironments)
        #expect(EnvironmentRestoreRefusal(try failure("backup_changed")) == .backupChanged)
        #expect(EnvironmentRestoreRefusal(try failure("storage_in_use")) == .storageInUse)
        #expect(EnvironmentRestoreRefusal(try failure("processes_unknown")) == .processesUnknown)
        #expect(EnvironmentRestoreRefusal.storageInUse.words?.title == "The Claude app or another program is using the app's stored data")
        #expect(EnvironmentRestoreRefusal.storageInUse.words?.text == "Quit the Claude app first.")
        #expect(EnvironmentRestoreRefusal.processesUnknown.words?.title
            == "Chatkeep cannot see whether the Claude app is running, so it will not put a backup back now")
        #expect(EnvironmentRestoreRefusal.processesUnknown.words?.text == "")
        // Without a reason, or with one this app does not know, the tool's own message shows,
        // whatever the message says.
        #expect(EnvironmentRestoreRefusal(try failure(nil)) == .other)
        #expect(EnvironmentRestoreRefusal(try failure("disk_full")) == .other)
    }
}

/// `data.app.running` is null when the running programs could not be read: not known.
struct UnknownAppStateTests {
    @Test func aRunningStateThatCannotBeReadIsNotKnown() throws {
        let list = try #require(try Fixture.decode("claude-accounts-ls-app-unknown", as: AccountList.self).data)
        let app = try #require(list.app)
        #expect(app.running == nil)
        #expect(app.error == "The running programs could not be read.")
        let account = try #require(list.accounts.first)
        #expect(ClaudeAppPresence.of(account, app: app) == .signedIn)
        #expect(ClaudeAppPresence.of(member: "x/o", signedIn: false, app: app) == .signedOut)
        #expect(TodoAccountState.of(member: account.member, signedIn: true, app: app) == .signedIn)
        #expect(TodoBanner.text(app: app) == TodoBanner.usual)
        #expect(EnvironmentRestoreAvailability.problem(app: app) == nil)
        #expect(ClaudeAppOpen.account(app) == nil)
        // A list that could be read still has no error.
        let known = try #require(try Fixture.decode("claude-accounts-ls-app", as: AccountList.self).data)
        #expect(known.app?.error == nil)
    }
}
