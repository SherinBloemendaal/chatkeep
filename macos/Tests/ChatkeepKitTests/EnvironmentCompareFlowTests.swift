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

/// A stand-in tool for `claude sync decide`: it writes the arguments of every run to `calls`, one
/// run per line, and answers with a report, or with a failure while the file `fail` exists.
private struct DecideTool {
    let folder: URL
    let runner: ChatkeepRunner

    init() throws {
        folder = FileManager.default.temporaryDirectory.appending(path: "ChatkeepCompareTests-\(UUID().uuidString)")
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        let tool = folder.appending(path: "chatkeep")
        let calls = folder.appending(path: "calls").path
        let fail = folder.appending(path: "fail").path
        let reason = folder.appending(path: "reason").path
        let script = """
        #!/bin/sh
        printf '%s\\n' "$*" >> '\(calls)'
        if [ -e '\(fail)' ]; then
            why=null
            [ -e '\(reason)' ] && why="\\"$(cat '\(reason)')\\""
            printf '%s\\n' '{"ok":false,"command":"claude sync decide","error":{"kind":"failed","message":"It went wrong.","hint":null,"queue_args":null,"reason":'"$why"'},"results":[]}'
            exit 1
        fi
        printf '%s\\n' '{"ok":true,"command":"claude sync decide","dry_run":false,"results":[{"tool":null,"data":{"title":"Decide","warnings":[],"skipped":[],"applied":["use the version of Work"],"rewritten_keys":[]}}]}'
        """
        try Data(script.utf8).write(to: tool)
        try FileManager.default.setAttributes([.posixPermissions: 0o755], ofItemAtPath: tool.path)
        runner = ChatkeepRunner(executable: tool)
    }

    var calls: [String] {
        let text = (try? String(contentsOf: folder.appending(path: "calls"), encoding: .utf8)) ?? ""
        return text.split(separator: "\n").map(String.init)
    }

    /// Refuses every run with `error.reason` from now on.
    func refusing(_ reason: String) throws {
        try Data(reason.utf8).write(to: folder.appending(path: "reason"))
        try failing(true)
    }

    func failing(_ fails: Bool) throws {
        let fail = folder.appending(path: "fail")
        if fails {
            try Data().write(to: fail)
        } else {
            try? FileManager.default.removeItem(at: fail)
        }
    }

    func remove() {
        try? FileManager.default.removeItem(at: folder)
    }
}

private func summary(_ model: String, lastUsed: Date? = nil) -> EnvironmentSummary {
    EnvironmentSummary(
        name: "api", target: nil, cwd: "/p/api", folders: [], folderSettings: [:],
        model: model, effort: nil, worktree: nil, fastMode: nil, lastUsed: lastUsed
    )
}

private func version(_ accounts: [String], _ model: String) -> SyncPending.Conflict.Version {
    .init(accounts: accounts, environment: summary(model))
}

private func conflict(_ versions: [SyncPending.Conflict.Version], waits: Bool = false, fingerprint: String? = nil) -> SyncPending.Conflict {
    SyncPending.Conflict(
        key: "env:api", kind: .environment, title: "api", agreedBefore: true, waits: waits, differs: [.model],
        versions: versions, alsoChanges: [], fingerprint: fingerprint
    )
}

private let work = version(["work/o"], "opus")
private let personal = version(["personal/o"], "sonnet")
private let studio = version(["studio/o"], "haiku")

/// The compare dialog of an environment that differs between accounts: which version is picked,
/// and that Use This Version is previewed before anything changes.
@MainActor
struct EnvironmentCompareFlowTests {
    /// The list is sorted "used last first" and read again whenever the app comes to the front,
    /// so the pick follows the version, not its place in the list.
    @Test func thePickFollowsTheVersionWhenTheOrderChanges() {
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal, studio]))
        compare.pick(personal)
        #expect(compare.pickedIndex == 1)

        compare.show(conflict([personal, studio, work]))
        #expect(compare.picked == personal)
        #expect(compare.pickedIndex == 0)
        #expect(compare.useCommand?.command(.apply).argv
            == ["--json", "claude", "sync", "decide", "-y", "--exact", "--use=env:api=personal/o", "--", "work"])
    }

    @Test func thePickIsClearedWhenItsVersionIsGone() {
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal, studio]))
        compare.pick(studio)

        // Someone changed the studio version in the Claude app: it is no longer the one picked.
        compare.show(conflict([work, personal, version(["studio/o"], "opus")]))
        #expect(compare.picked == nil)
        #expect(compare.pickedIndex == nil)
        #expect(compare.useCommand == nil)
        #expect(compare.useProblem == "Click a version first.")
    }

    @Test func aSingleVersionIsPickedByItself() {
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work]))
        #expect(compare.picked == work)
        #expect(compare.nextStep == .preview)
    }

    /// Use This Version runs the dry run and shows it; only Apply runs it for real, and only the
    /// command that was previewed.
    @Test func useThisVersionIsPreviewedBeforeItIsApplied() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal]))
        compare.pick(personal)
        #expect(compare.nextStep == .preview)
        await expectNoRun(compare.apply(with: tool.runner))
        #expect(tool.calls.isEmpty)

        await compare.previewUse(with: tool.runner)?.value
        #expect(tool.calls == ["--json claude sync decide -n --exact --use=env:api=personal/o -- work"])
        #expect(compare.preview != nil)
        #expect(compare.nextStep == .apply)

        await compare.apply(with: tool.runner)?.value
        #expect(tool.calls.last == "--json claude sync decide -y --exact --use=env:api=personal/o -- work")
        #expect(compare.flow.isFinished)
        #expect(compare.nextStep == .done)
    }

    /// Return follows the next step: before a preview it previews, never applies.
    @Test func aNewPickMakesThePreviewStale() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal]))
        compare.pick(work)
        await compare.previewUse(with: tool.runner)?.value
        #expect(compare.nextStep == .apply)

        compare.pick(personal)
        #expect(compare.isStale)
        #expect(compare.nextStep == .preview)
        await expectNoRun(compare.apply(with: tool.runner))
        #expect(tool.calls.count == 1)
    }

    /// A reload that changes anything the preview was taken on makes it stale, also when the
    /// command stays the same: a version not picked, a setting, or the members of the profile.
    @Test func aReloadOfAnyKindMakesThePreviewStale() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal]), members: ["work/o", "personal/o"])
        compare.pick(personal)
        await compare.previewUse(with: tool.runner)?.value
        #expect(compare.nextStep == .apply)

        // Work changes to haiku in the Claude app; the pick and the command stay the same.
        let workNow = version(["work/o"], "haiku")
        compare.show(conflict([workNow, personal]), members: ["work/o", "personal/o"])
        #expect(compare.conflict == conflict([workNow, personal]))
        #expect(compare.picked == personal)
        #expect(compare.isStale)
        #expect(compare.nextStep == .preview)
        await expectNoRun(compare.apply(with: tool.runner))

        await compare.previewUse(with: tool.runner)?.value
        #expect(compare.nextStep == .apply)
        // A new member of the profile would also get the version.
        compare.show(conflict([workNow, personal]), members: ["work/o", "personal/o", "studio/o"])
        #expect(compare.isStale)
        await compare.previewUse(with: tool.runner)?.value
        // Whether the app waits is part of it too.
        compare.show(conflict([workNow, personal], waits: true), members: ["work/o", "personal/o", "studio/o"])
        #expect(compare.nextStep != .apply)
        #expect(tool.calls.filter { $0.contains(" -y ") }.isEmpty)
    }

    /// A reload that lands while the dry run runs is kept, and makes that preview stale once
    /// it is there.
    @Test func aReloadDuringTheDryRunMakesItStale() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal]))
        compare.pick(personal)
        let running = try #require(compare.previewUse(with: tool.runner))
        let workNow = version(["work/o"], "haiku")
        compare.show(conflict([workNow, personal]))
        await running.value
        #expect(compare.conflict == conflict([workNow, personal]))
        #expect(compare.isStale)
        #expect(compare.nextStep == .preview)
    }

    /// The dry run lands while a reload is kept: the reload is taken in the same step, so there
    /// is no moment where Apply runs the preview of the older data.
    @Test func applyNeverRunsAPreviewOfOlderData() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal]))
        compare.pick(personal)
        _ = compare.previewUse(with: tool.runner)
        compare.show(conflict([version(["work/o"], "haiku"), personal]))
        while compare.preview == nil {
            await Task.yield()
        }
        #expect(compare.isStale)
        #expect(compare.nextStep == .preview)
        await expectNoRun(compare.apply(with: tool.runner))
        #expect(tool.calls.filter { $0.contains(" -y ") }.isEmpty)
    }

    /// The fingerprint of the conflict as shown goes with every run, so the tool refuses when it
    /// changed since; without one nothing extra is sent.
    @Test func everyRunExpectsTheConflictAsShown() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal], fingerprint: "f1"))
        compare.pick(personal)
        await compare.previewUse(with: tool.runner)?.value
        await compare.apply(with: tool.runner)?.value
        #expect(tool.calls == [
            "--json claude sync decide -n --exact --use=env:api=personal/o --expect=env:api=f1 -- work",
            "--json claude sync decide -y --exact --use=env:api=personal/o --expect=env:api=f1 -- work",
        ])

        let apart = EnvironmentCompareFlow(profile: "work", key: "env:api")
        apart.show(conflict([work, personal], fingerprint: "f2"))
        await apart.keepApart(with: tool.runner)?.value
        #expect(tool.calls.last == "--json claude sync decide -y --exact --keep-apart=env:api --expect=env:api=f2 -- work")

        let old = EnvironmentCompareFlow(profile: "work", key: "env:api")
        old.show(conflict([work, personal]))
        await old.keepApart(with: tool.runner)?.value
        #expect(tool.calls.last == "--json claude sync decide -y --exact --keep-apart=env:api -- work")
    }

    /// A new fingerprint alone makes the preview stale.
    @Test func aNewFingerprintMakesThePreviewStale() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal], fingerprint: "f1"))
        compare.pick(personal)
        await compare.previewUse(with: tool.runner)?.value
        compare.show(conflict([work, personal], fingerprint: "f2"))
        #expect(compare.isStale)
        #expect(compare.nextStep == .preview)
    }

    /// When the tool says the conflict changed, nothing changed: the preview goes, what waits is
    /// read again, the pick stays only if its version is unchanged, and a notice says so.
    @Test func aChangedConflictIsShownAgain() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        var reloads = 0
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.reloadWaiting = { reloads += 1 }
        compare.show(conflict([work, personal], fingerprint: "f1"))
        compare.pick(personal)
        await compare.previewUse(with: tool.runner)?.value
        try tool.refusing("conflict_changed")
        await compare.apply(with: tool.runner)?.value

        #expect(reloads == 1)
        #expect(!compare.isFailed)
        #expect(compare.preview == nil)
        #expect(compare.changedNotice == "api changed since it was shown. Look at it again before you choose.")
        #expect(compare.nextStep == .preview)
        // The new list: Personal is the same, so it stays picked; a new preview is needed.
        compare.show(conflict([version(["work/o"], "haiku"), personal], fingerprint: "f2"))
        #expect(compare.picked == personal)
        #expect(compare.nextStep == .preview)
        compare.show(conflict([version(["work/o"], "haiku"), version(["personal/o"], "haiku")], fingerprint: "f3"))
        #expect(compare.picked == nil)
    }

    /// After a failure the cards cannot be clicked, and Try Again runs exactly what failed on
    /// the newest list: a reload that came meanwhile is taken first.
    @Test func afterAFailureTheCardsAreLockedAndTryAgainRepeatsIt() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal]))
        compare.pick(work)
        await compare.previewUse(with: tool.runner)?.value
        try tool.failing(true)
        await compare.apply(with: tool.runner)?.value
        #expect(compare.isFailed)
        #expect(compare.cardsLocked)
        #expect(compare.nextStep == .tryAgain)

        compare.pick(personal)
        #expect(compare.picked == work)
        // A list read while the failure shows is kept for Try Again. Here only Personal changed.
        let personalNow = version(["personal/o"], "haiku")
        compare.show(conflict([work, personalNow]))

        try tool.failing(false)
        await compare.tryAgain(with: tool.runner)?.value
        #expect(compare.conflict == conflict([work, personalNow]))
        // Try Again shows the preview of what failed again, on the new list; Apply then runs it.
        #expect(tool.calls.last == "--json claude sync decide -n --exact --use=env:api=work/o -- work")
        #expect(compare.nextStep == .apply)
        #expect(!compare.isStale)
    }

    /// When the picked version itself changed meanwhile, Try Again clears the pick and runs
    /// nothing: the user picks again.
    @Test func tryAgainClearsAPickWhoseVersionChanged() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal]))
        compare.pick(work)
        try tool.failing(true)
        await compare.previewUse(with: tool.runner)?.value
        #expect(compare.isFailed)
        compare.show(conflict([version(["work/o"], "haiku"), personal]))

        try tool.failing(false)
        await expectNoRun(compare.tryAgain(with: tool.runner))
        #expect(compare.picked == nil)
        #expect(!compare.isFailed)
        #expect(!compare.cardsLocked)
        #expect(compare.nextStep == .none)
        #expect(tool.calls.count == 1)
    }

    @Test func tryAgainRepeatsAFailedKeepApart() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        compare.show(conflict([work, personal]))
        compare.pick(personal)
        try tool.failing(true)
        await compare.keepApart(with: tool.runner)?.value
        #expect(compare.isFailed)
        #expect(compare.ran == .keepApart)

        try tool.failing(false)
        await compare.tryAgain(with: tool.runner)?.value
        #expect(tool.calls == [
            "--json claude sync decide -y --exact --keep-apart=env:api -- work",
            "--json claude sync decide -y --exact --keep-apart=env:api -- work",
        ])
        #expect(compare.flow.isFinished)
    }

    /// Keep them apart changes only what Chatkeep records, so it runs at once; it is the only
    /// command a flow runs without a preview.
    @Test func keepingApartIsTheOnlyChoiceThatRunsWithoutAPreview() async throws {
        let tool = try DecideTool()
        defer { tool.remove() }
        let flow = WriteFlow<Report>()

        await flow.recordKeepApart("env:api", in: "work", with: tool.runner)?.value

        #expect(tool.calls == ["--json claude sync decide -y --exact --keep-apart=env:api -- work"])
        #expect(flow.isFinished)
    }
}

/// `claude sync decide --exact` takes a version only by a whole `account/organization`.
@MainActor
struct ExactAccountTests {
    @Test func aVersionIsNamedOnlyByAWholeMember() {
        let compare = EnvironmentCompareFlow(profile: "work", key: "env:api")
        let partial = version(["9eee66ff"], "opus")
        compare.show(conflict([partial, personal]))
        compare.pick(partial)
        #expect(compare.useCommand == nil)
        #expect(compare.useProblem == "Chatkeep cannot name an account of this version in full, so it cannot use this version.")

        compare.pick(personal)
        #expect(compare.useProblem == nil)
        #expect(compare.useCommand?.command(.preview).argv.contains("--use=env:api=personal/o") == true)
    }
}

/// How many accounts get a picked version: an environment belongs to the account, so two
/// organizations of one account count once.
struct ReceivingAccountsTests {
    @Test func organizationsOfOneAccountCountOnce() {
        let two = conflict([version(["a/o", "a/o2"], "opus"), version(["b/o"], "sonnet")])
        #expect(two.receivers(of: 0, profileMembers: nil).count == 1)
        #expect(two.receivers(of: 1, profileMembers: nil) == ["a/o", "a/o2"])
        #expect(two.receivingAccounts(of: 1, profileMembers: nil) == 1)
        #expect(two.receivingAccounts(of: 0, profileMembers: ["a/o", "a/o2", "b/o", "b/o2", "c/o"]) == 2)
        #expect(two.receivingAccounts(of: 7, profileMembers: nil) == 0)
        #expect(SyncPending.Conflict.accountCount(["a/o", "a/o2", "b/o", "c"]) == 3)
    }
}
