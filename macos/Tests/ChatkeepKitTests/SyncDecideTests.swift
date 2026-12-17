@testable import ChatkeepKit
import Foundation
import Testing

private let work = "9eee66ff-0000-4000-8000-00000000009e/3a0a0a0a-0000-4000-8000-00000000003a"
private let personal = "1d2c3b4a-0000-4000-8000-000000000001/d60c0c0c-0000-4000-8000-0000000000d6"

private func pending() throws -> SyncPending {
    try #require(try Fixture.decode("claude-sync-pending-environments", as: SyncPending.self).data)
}

private func item(
    _ kind: SyncKind?,
    _ id: String,
    title: String? = nil,
    waits: Bool = false,
    deleted: [String] = ["a/o"],
    listed: [String] = ["b/o"]
) -> SyncPending.Chat {
    SyncPending.Chat(kind: kind, chat: id, title: title, deletedIn: deleted, listedIn: listed, removeWaits: waits, environment: nil)
}

private func members(_ count: Int) -> [String] {
    (0..<count).map { "m\($0)/o" }
}

private func summary(_ model: String) -> EnvironmentSummary {
    EnvironmentSummary(
        name: "api", target: nil, cwd: "/p/api", folders: [], folderSettings: [:],
        model: model, effort: nil, worktree: nil, fastMode: nil, lastUsed: nil
    )
}

private func conflict(versions: [[String]], waits: Bool = false) -> SyncPending.Conflict {
    SyncPending.Conflict(
        key: "env:api", kind: .environment, title: "api", agreedBefore: false, waits: waits, differs: [.model],
        versions: versions.enumerated().map { index, accounts in .init(accounts: accounts, environment: summary("claude-opus-5-\(index)")) },
        alsoChanges: []
    )
}

/// The decide dialog and the compare dialog: what each shows, what can be chosen, and the
/// `claude sync decide` they run.
struct SyncDecideTests {
    @Test func eachScreenShowsOnlyItsOwnKind() throws {
        let everything = try pending().profiles[0]
        func shown(_ scope: DecideScope) -> [String] {
            everything.chats.filter(scope.shows).map(\.id)
        }
        #expect(shown(.everything) == ["70aa11bb-0000-4000-8000-000000000070", "local_0c1d2e3f", "task:daily-mail-round", "env:api + frontend"])
        #expect(shown(.part(.chats)) == ["70aa11bb-0000-4000-8000-000000000070", "local_0c1d2e3f"])
        #expect(shown(.part(.tasks)) == ["task:daily-mail-round"])
        #expect(shown(.part(.environments)) == ["env:api + frontend"])

        // Environments that differ show with everything and on the Environments screen only.
        #expect(everything.conflicts.filter(DecideScope.everything.shows).count == 1)
        #expect(everything.conflicts.filter(DecideScope.part(.environments).shows).count == 1)
        #expect(everything.conflicts.filter(DecideScope.part(.chats).shows).isEmpty)
        #expect(everything.conflicts.filter(DecideScope.part(.tasks).shows).isEmpty)

        // A chat from a tool that wrote no kind is a chat; a kind this app does not know shows
        // only for the whole profile.
        #expect(DecideScope.part(.chats).shows(item(nil, "old")))
        let newer = item(.unknown("prompt"), "prompt:1")
        #expect(DecideScope.everything.shows(newer))
        for part in SyncItems.Part.allCases {
            #expect(!DecideScope.part(part).shows(newer))
        }
    }

    @Test func theTitleNamesTheKindAndTheProfile() throws {
        let everything = try pending().profiles[0]
        let chats = everything.chats
        #expect(DecideScope.part(.chats).title(chats, conflicts: [], profile: "everything") == "Deleted chats in everything")
        #expect(DecideScope.part(.tasks).title(chats, conflicts: [], profile: "everything") == "Deleted scheduled tasks in everything")
        #expect(DecideScope.part(.environments).title(chats, conflicts: everything.conflicts, profile: "everything")
            == "Deleted environments in everything")
        // The whole profile keeps the mixed title.
        #expect(DecideScope.everything.title(chats, conflicts: everything.conflicts, profile: "everything") == "Deleted items in everything")
        #expect(DecideScope.everything.title([item(.chat, "c"), item(.task, "task:t")], conflicts: [], profile: "work")
            == "Deleted chats and tasks in work")

        #expect(DecideScope.part(.chats).nothingChosenReason == "Choose for at least one chat first.")
        #expect(DecideScope.part(.tasks).nothingChosenReason == "Choose for at least one scheduled task first.")
        #expect(DecideScope.part(.environments).nothingChosenReason == "Choose for at least one environment first.")
        #expect(DecideScope.everything.nothingChosenReason == "Choose for at least one item first.")
    }

    @Test func whichChoicesAnItemAllowsAndWhyNot() {
        let free = item(.chat, "c1")
        for decision in SyncDecision.allCases {
            #expect(free.problem(for: decision) == nil)
        }
        #expect(free.waitNote(openAccount: "Work") == nil)

        // A chat in a list the Claude app holds: only removing it waits.
        let held = item(.chat, "c2", waits: true)
        #expect(held.problem(for: .remove)
            == "The Claude app holds a list this chat is in and would write it back. Quit the app, or switch it to another organization, to remove it.")
        #expect(held.problem(for: .keep) == nil)
        #expect(held.problem(for: .restore) == nil)
        #expect(held.waitNote(openAccount: "Acme team")
            == "The Claude app has Acme team open. Quit it, or switch to another organization, to remove this chat.")
        #expect(held.waitNote(openAccount: nil)
            == "The Claude app is open with an account that lists it. Quit it, or switch to another organization, to remove this chat.")

        let task = item(.task, "task:t", waits: true)
        #expect(task.problem(for: .remove)
            == "The Claude app holds a list this scheduled task is in and would write it back. Quit the app, or switch it to another organization, to remove it.")
        #expect(task.problem(for: .keep) == nil)
        #expect(task.problem(for: .restore) == nil)
        #expect(task.waitNote(openAccount: "Acme team")
            == "The Claude app has Acme team open and would write its own list back. Quit it, or switch to another organization, to remove this task.")

        // An environment while the Claude app is open: only Keep.
        let environment = item(.environment, "env:e", waits: true)
        #expect(environment.problem(for: .remove) == "Environments change only while the Claude app is quit. Keep works now.")
        #expect(environment.problem(for: .restore) == "Environments change only while the Claude app is quit. Keep works now.")
        #expect(environment.problem(for: .keep) == nil)
        #expect(environment.waitNote(openAccount: "Work")
            == "Remove and Put back change the environments, and that needs the Claude app quit. Keep works now.")
    }

    @Test func aChoiceThatWaitsIsNotTaken() {
        let free = item(.chat, "c1")
        let environment = item(.environment, "env:e", waits: true)
        var choices = DeleteChoices()
        choices.set(.remove, for: environment)
        #expect(choices.decision(for: environment) == nil)
        choices.set(.keep, for: environment)
        #expect(choices.decision(for: environment) == .keep)

        // Set All To skips the rows where it waits: they keep their own choice.
        choices.setAll(.remove, in: [free, environment])
        #expect(choices.decision(for: free) == .remove)
        #expect(choices.decision(for: environment) == .keep)
        choices.setAll(nil, in: [free, environment])
        #expect(choices.decision(for: free) == nil)
        #expect(choices.decision(for: environment) == nil)

        // A pick from before the Claude app opened counts as not chosen.
        let before = DeleteChoices(["env:e": .restore, "c1": .restore])
        #expect(before.decision(for: environment) == nil)
        #expect(before.decision(for: free) == .restore)
        #expect(before.decisions(in: [free, environment]) == ["c1": .restore])
    }

    @Test func theFooterCountsWhatIsChosenAndWhatWaits() {
        let items = [item(.chat, "a"), item(.chat, "b"), item(.chat, "c", waits: true)]
        var choices = DeleteChoices()
        #expect(choices.footer(items) == "0 of 3 chosen, 1 waits")
        #expect(choices.applyLabel(items) == "Apply")
        choices.set(.remove, for: items[0])
        #expect(choices.applyLabel(items) == "Apply 1 decision")
        choices.set(.keep, for: items[1])
        #expect(choices.footer(items) == "2 of 3 chosen, 1 waits")
        #expect(choices.applyLabel(items) == "Apply 2 decisions")
        // A waiting item that is chosen no longer waits.
        choices.set(.keep, for: items[2])
        #expect(choices.footer(items) == "3 of 3 chosen")
        #expect(DeleteChoices().footer([item(.task, "task:a", waits: true), item(.task, "task:b", waits: true)]) == "0 of 2 chosen, 2 wait")
        #expect(choices.footer([]) == nil)

        #expect(DeleteChoices.applyingText(1) == "Applying 1 decision\u{2026}")
        #expect(DeleteChoices.applyingText(2) == "Applying 2 decisions\u{2026}")
        #expect(DeleteChoices.appliedTitle(1) == "1 decision applied")
        #expect(DeleteChoices.appliedTitle(4) == "4 decisions applied")
    }

    @Test func theDecideCommandFollowsTheChoices() throws {
        let everything = try pending().profiles[0]
        let items = everything.chats
        var choices = DeleteChoices()
        #expect(choices.command(profile: "everything", items: items) == nil)

        choices.set(.remove, for: items[0])
        choices.set(.keep, for: items[1])
        // The task waits for removal only: putting it back can be chosen.
        choices.set(.restore, for: items[2])
        // The environment waits while the app is open: only Keep is taken.
        choices.set(.remove, for: items[3])
        #expect(choices.decision(for: items[3]) == nil)
        choices.set(.keep, for: items[3])

        let command = try #require(choices.command(profile: "everything", items: items))
        #expect(command.command(.preview).argv == [
            "--json", "claude", "sync", "decide", "-n", "--exact",
            "--remove=70aa11bb-0000-4000-8000-000000000070",
            "--keep=env:api + frontend", "--keep=local_0c1d2e3f",
            "--restore=task:daily-mail-round",
            "--", "everything",
        ])

        // The Chats screen decides only on the chats it shows.
        let chats = items.filter(DecideScope.part(.chats).shows)
        #expect(try #require(choices.command(profile: "everything", items: chats)).command(.apply).argv == [
            "--json", "claude", "sync", "decide", "-y", "--exact",
            "--remove=70aa11bb-0000-4000-8000-000000000070", "--keep=local_0c1d2e3f",
            "--", "everything",
        ])

        // The compare dialog: Use This Version names the picked version by an account that holds
        // it; Keep them apart names the environment only.
        let infra = try #require(everything.conflicts.first)
        let use = ConflictDecision.use(account: try #require(infra.versions[1].accounts.first))
        #expect(CLI.decideSync("everything", decisions: [:], conflicts: [infra.key: use]).command(.apply).argv
            == ["--json", "claude", "sync", "decide", "-y", "--exact", "--use=env:infra review=\(personal)", "--", "everything"])
        #expect(CLI.decideSync("everything", decisions: [:], conflicts: [infra.key: .keepApart]).command(.apply).argv
            == ["--json", "claude", "sync", "decide", "-y", "--exact", "--keep-apart=env:infra review", "--", "everything"])
    }

    @Test func whenUseThisVersionIsAvailable() throws {
        let profiles = try pending().profiles
        let infra = try #require(profiles[0].conflicts.first)
        #expect(infra.useProblem(picked: nil) == "Click a version first.")
        #expect(infra.useProblem(picked: 0) == nil)
        #expect(infra.useProblem(picked: 1) == nil)
        #expect(infra.useProblem(picked: 2) == "Click a version first.")

        // While the Claude app is open no version can be used; keeping them apart works.
        let sandbox = try #require(profiles[1].conflicts.first)
        #expect(sandbox.waits)
        #expect(sandbox.useProblem(picked: 0)
            == "Environments change only while the Claude app is quit. Quit it and choose again. Keep them apart works now.")
        #expect(sandbox.keepApartTitle == "Keep them apart")

        let one = conflict(versions: [[work]], waits: true)
        #expect(one.keepApartTitle == "Keep it out of those accounts")
        #expect(one.useProblem(picked: 0)
            == "Environments change only while the Claude app is quit. Quit it and choose again. Keep it out of those accounts works now.")
        #expect(conflict(versions: [[work]]).useProblem(picked: 0) == nil)
    }

    /// Each conflict carries a fingerprint of how it is now; an older tool writes none.
    @Test func aConflictCarriesItsFingerprint() throws {
        let profiles = try pending().profiles
        #expect(profiles[0].conflicts.first?.fingerprint == "9c1d2e3f4a5b6c7d")
        #expect(profiles[1].conflicts.first?.fingerprint == nil)
    }

    @Test func theLineUnderTheCompareTitle() throws {
        let profiles = try pending().profiles
        let infra = try #require(profiles[0].conflicts.first)
        #expect(infra.compareDialogTitle == "Compare Infra review")
        #expect(infra.agreementLine == "Chatkeep has not synced it before, so it cannot tell which version you changed.")
        let sandbox = try #require(profiles[1].conflicts.first)
        #expect(sandbox.agreementLine == "Both accounts changed it since the last sync.")
        var many = conflict(versions: [["a/o", "b/o"], ["c/o"]])
        many.agreedBefore = true
        #expect(many.agreementLine == "The accounts changed it in different ways since the last sync.")
        #expect(conflict(versions: [[work]]).agreementLine == nil)
    }

    @Test func whoGetsAPickedVersion() {
        let two = conflict(versions: [["a/o", "a/o2"], ["b/o"]])
        // Without the profile's members: the members of the other versions.
        #expect(two.receivers(of: 0, profileMembers: nil) == ["b/o"])
        #expect(two.receivers(of: 1, profileMembers: nil) == ["a/o", "a/o2"])
        // With them: also the accounts that never had it, but not the ones that deleted it.
        #expect(two.receivers(of: 0, profileMembers: ["a/o", "a/o2", "b/o", "c/o", "d/o"], deletedIn: ["d/o"]) == ["b/o", "c/o"])
        #expect(two.receivers(of: 5, profileMembers: nil).isEmpty)
        #expect(conflict(versions: [["a/o"]]).receivers(of: 0, profileMembers: ["a/o", "b/o", "c/o"]) == ["b/o", "c/o"])

        #expect(SyncPending.Conflict.receiversLine(0) == nil)
        #expect(SyncPending.Conflict.receiversLine(1) == "1 account gets this version")
        #expect(SyncPending.Conflict.receiversLine(3) == "3 accounts get this version")
    }

    @Test func whatTheDialogSaysOnceApplied() {
        let name: ([String]) -> String = { $0.count == 1 ? "Personal" : "\($0.count) names" }
        let invoice = item(.chat, "a", title: "Refactor invoice export", listed: members(6))
        let trip = item(.chat, "b", title: "Trip planning notes", listed: members(5))
        let spike = item(.chat, "c", title: "Old spike", listed: members(2))
        let mail = item(.task, "task:m", title: "Daily mail round", listed: members(6))
        let backup = item(.task, "task:b", title: "Back up notes", listed: members(5))
        let infra = item(.environment, "env:infra", title: "infra review", deleted: ["p/o"])

        #expect(DecideOutcome.summary([(invoice, .remove), (trip, .keep)], name: name)
            == "1 chat removed from 6 accounts, 1 kept in 5 accounts")
        #expect(DecideOutcome.summary([(invoice, .remove), (spike, .remove), (trip, .keep)], name: name)
            == "2 chats removed, 1 kept in 5 accounts")
        // Two kinds: each part names its own.
        #expect(DecideOutcome.summary([(invoice, .remove), (mail, .keep)], name: name)
            == "1 chat removed from 6 accounts, 1 scheduled task kept in 6 accounts")
        #expect(DecideOutcome.summary([(mail, .remove)], name: name) == "\u{201C}Daily mail round\u{201D} removed from 6 accounts")
        #expect(DecideOutcome.summary([(infra, .restore)], name: name) == "\u{201C}infra review\u{201D} put back in Personal")
        #expect(DecideOutcome.summary([], name: name) == nil)
        // When the report warns, only what was kept is said to be done.
        #expect(DecideOutcome.summary([(invoice, .remove), (trip, .keep)], keepsOnly: true, name: name)
            == "\u{201C}Trip planning notes\u{201D} kept in 5 accounts")
        #expect(DecideOutcome.summary([(invoice, .remove)], keepsOnly: true, name: name) == nil)

        #expect(DecideOutcome.detail([(invoice, .remove), (trip, .keep)], profile: "everything")
            == "The chats themselves stay on this Mac: only the chat lists in the Claude app changed.")
        #expect(DecideOutcome.detail([(mail, .remove)], profile: "everything") == "It no longer runs in any account of everything.")
        #expect(DecideOutcome.detail([(mail, .remove), (backup, .remove)], profile: "everything")
            == "They no longer run in any account of everything.")
        #expect(DecideOutcome.detail([(infra, .restore)], profile: "everything")
            == "A backup from before this change is kept. Restore backup puts it back.")
        #expect(DecideOutcome.detail([(backup, .keep)], profile: "everything") == "You are not asked about it again.")
        #expect(DecideOutcome.detail([(mail, .keep), (backup, .keep)], profile: "everything") == "You are not asked about them again.")
    }

    @Test func aWarningBecomesANotice() {
        let waits = WarningNotice.split("1 removal waits for the organization the desktop app is open with; quit the app or switch it to another organization and decide again")
        #expect(waits.title == "1 removal waits for the organization the desktop app is open with")
        #expect(waits.text == "Quit the app or switch it to another organization and decide again.")
        let stuck = WarningNotice.split("2 chats cannot be put back: no transcript on this machine")
        #expect(stuck.title == "2 chats cannot be put back")
        #expect(stuck.text == "No transcript on this machine.")
        let plain = WarningNotice.split("choosing Api also changes the model of Api tests")
        #expect(plain.title == "Choosing Api also changes the model of Api tests")
        #expect(plain.text.isEmpty)
    }
}
