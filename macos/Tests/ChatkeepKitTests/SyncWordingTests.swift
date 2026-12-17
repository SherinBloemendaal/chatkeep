@testable import ChatkeepKit
import Foundation
import Testing

private func item(_ kind: SyncKind?, _ id: String = UUID().uuidString) -> SyncPending.Chat {
    SyncPending.Chat(kind: kind, chat: id, title: nil, deletedIn: ["a/o"], listedIn: ["b/o"], removeWaits: false, environment: nil)
}

private func summary(
    name: String = "work",
    cwd: String? = nil,
    folders: [String] = [],
    model: String? = nil,
    effort: String? = nil
) -> EnvironmentSummary {
    EnvironmentSummary(
        name: name, target: nil, cwd: cwd, folders: folders, folderSettings: [:],
        model: model, effort: effort, worktree: nil, fastMode: nil, lastUsed: nil
    )
}

private func conflict(differs: [EnvironmentSummary.Field] = [.model], alsoChanges: [String] = []) -> SyncPending.Conflict {
    SyncPending.Conflict(
        key: "env:work", kind: .environment, title: "work", agreedBefore: false, waits: false, differs: differs,
        versions: [
            .init(accounts: ["a/o"], environment: summary(model: "claude-opus-5-5")),
            .init(accounts: ["b/o"], environment: summary(model: "claude-sonnet-5-5")),
        ],
        alsoChanges: alsoChanges
    )
}

/// What the app says about what waits for a decision and about environments, in words.
struct SyncWordingTests {
    @Test func whatWaitsNamesEachKindWithItsOwnCount() {
        #expect(SyncPending.counted([item(.chat)]) == "1 chat")
        #expect(SyncPending.counted([item(.chat), item(nil)]) == "2 chats")
        #expect(SyncPending.counted([item(.task)]) == "1 scheduled task")
        #expect(SyncPending.counted([item(.task), item(.task), item(.task)]) == "3 scheduled tasks")
        #expect(SyncPending.counted([item(.environment)]) == "1 environment")
        #expect(SyncPending.counted([item(.chat), item(.task), item(.chat)]) == "2 chats and 1 scheduled task")
        #expect(SyncPending.counted([item(.environment), item(.chat), item(.task), item(.chat)])
            == "2 chats, 1 scheduled task and 1 environment")
        #expect(SyncPending.counted([]) == "nothing")
    }

    @Test func anEnvironmentThatDiffersCountsAsAnEnvironment() {
        #expect(SyncPending.counted([], conflicts: [conflict()]) == "1 environment")
        #expect(SyncPending.counted([item(.environment)], conflicts: [conflict()]) == "2 environments")
        #expect(SyncPending.counted([item(.chat), item(.chat)], conflicts: [conflict()]) == "2 chats and 1 environment")
    }

    @Test func aKindFromANewerToolIsAnOtherItem() {
        #expect(SyncKind(rawValue: "environment") == .environment)
        #expect(SyncKind(rawValue: "skill") == .unknown("skill"))
        #expect(SyncPending.counted([item(.unknown("skill"))]) == "1 other item")
        #expect(SyncPending.counted([item(.chat), item(.unknown("skill")), item(.unknown("agent"))]) == "1 chat and 2 other items")
    }

    @Test func profileCountsDeletedItemsAndConflicts() {
        let profile = SyncPending.Profile(name: "work", error: nil, chats: [item(.chat), item(.task)], conflicts: [conflict()])
        #expect(profile.count == 3)
        #expect(SyncPending(profiles: [profile, profile]).count == 6)
    }

    @Test func theSheetTitleNamesItemsOnceAnEnvironmentIsInvolved() {
        #expect(SyncPending.deletedTitle([item(.chat), item(nil)]) == "Deleted chats")
        #expect(SyncPending.deletedTitle([item(.task)]) == "Deleted scheduled tasks")
        #expect(SyncPending.deletedTitle([item(.chat), item(.task)]) == "Deleted chats and tasks")
        #expect(SyncPending.deletedTitle([item(.chat), item(.environment)]) == "Deleted items")
        #expect(SyncPending.deletedTitle([item(.environment)]) == "Deleted items")
        #expect(SyncPending.deletedTitle([item(.chat)], conflicts: [conflict()]) == "Deleted items")
        #expect(SyncPending.deletedTitle([], conflicts: [conflict()]) == "Deleted items")
        #expect(SyncPending.deletedTitle([item(.unknown("skill"))]) == "Deleted items")
    }

    /// A log row from a tool that wrote no kind is a chat, as such a tool only synced chats; a
    /// note is about no one kind unless it names one.
    @Test func theKindALogRowShows() {
        func entry(_ action: SyncLog.Entry.Action, _ kind: SyncKind?) -> SyncLog.Entry {
            SyncLog.Entry(at: nil, profile: nil, action: action, chat: nil, kind: kind, title: nil, account: nil, source: .manual, changed: [], times: 1)
        }
        #expect(entry(.add, nil).shownKind == .chat)
        #expect(entry(.add, .environment).shownKind == .environment)
        #expect(entry(.note, nil).shownKind == nil)
        #expect(entry(.note, .environment).shownKind == .environment)
        #expect(entry(.note, .task).shownKind == .task)
    }

    /// Keeping never waits; putting back waits for an environment alone.
    @Test func whichDecisionsWaitWhileTheDesktopAppIsOpen() {
        func waiting(_ kind: SyncKind?, _ removeWaits: Bool) -> [Bool] {
            var chat = item(kind)
            chat.removeWaits = removeWaits
            return [chat.waits(for: .remove), chat.waits(for: .keep), chat.waits(for: .restore)]
        }
        #expect(waiting(.chat, true) == [true, false, false])
        #expect(waiting(nil, true) == [true, false, false])
        #expect(waiting(.task, true) == [true, false, false])
        #expect(waiting(.environment, true) == [true, false, true])
        for kind in [SyncKind.chat, .task, .environment] {
            #expect(waiting(kind, false) == [false, false, false])
        }
    }

    /// Names at most two other environments and counts the rest. `also_changes` is about every
    /// version, so with several versions a pick can change them; with one it does.
    @Test func whatPickingAVersionAlsoChanges() {
        #expect(conflict().alsoChangesTitle == nil)
        #expect(conflict(alsoChanges: ["api"]).alsoChangesTitle == "This can also change \u{201C}api\u{201D}")
        #expect(conflict(alsoChanges: ["api"]).alsoChangesText
            == "It starts in the same folder, and the Claude app keeps one model and effort per folder.")
        #expect(conflict(alsoChanges: ["api", "web + docs"]).alsoChangesTitle
            == "This can also change \u{201C}api\u{201D} and \u{201C}web + docs\u{201D}")
        #expect(conflict(alsoChanges: ["api", "web + docs"]).alsoChangesText
            == "They start in the same folder, and the Claude app keeps one model and effort per folder.")
        #expect(conflict(alsoChanges: ["a", "b", "c", "d"]).alsoChangesTitle
            == "This can also change \u{201C}a\u{201D}, \u{201C}b\u{201D} and 2 more")
        var one = conflict(alsoChanges: ["api tests"])
        one.versions.removeLast()
        #expect(one.alsoChangesTitle == "This also changes \u{201C}api tests\u{201D}")
    }

    @Test func whyAnEnvironmentWaits() {
        var two = conflict()
        #expect(!two.hasOneVersion)
        #expect(two.compareTitle == "\u{201C}work\u{201D} differs between accounts")
        #expect(two.compareIntro == "An environment is a saved way to start work in the Claude app: folders, model and effort. Pick the one every account should have.")
        #expect(two.whyItWaits == "chatkeep has not synced it before, so it cannot tell which one you changed.")
        two.agreedBefore = true
        #expect(two.whyItWaits == "Both accounts changed it since the last sync.")
        two.versions[0].accounts.append("c/o")
        #expect(two.whyItWaits == "The accounts changed it in different ways since the last sync.")

        // One version: every account that lists it agrees, whatever was synced before.
        var one = conflict(differs: [.model, .effort], alsoChanges: ["api"])
        one.versions.removeLast()
        #expect(one.hasOneVersion)
        #expect(one.compareTitle == "\u{201C}work\u{201D} shares a folder with another environment")
        #expect(one.compareIntro == "Model and effort belong to the folder in the Claude app. Copying this environment to the other accounts changes the other environment in that folder there.")
        for agreed in [false, true] {
            one.agreedBefore = agreed
            #expect(one.whyItWaits == "This environment cannot go to the other accounts without changing another environment in the same folder there.")
        }
    }

    @Test func wordsInASentence() {
        #expect(Words.list([]) == "")
        #expect(Words.list(["chats"]) == "chats")
        #expect(Words.list(["chats", "tasks"]) == "chats and tasks")
        #expect(Words.list(["chats", "tasks", "environments"]) == "chats, tasks and environments")
    }

    @Test func modelNamesAsPeopleSayThem() {
        #expect(EnvironmentSummary.modelName("claude-opus-5-5") == "Opus 5.5")
        #expect(EnvironmentSummary.modelName("claude-sonnet-4-5") == "Sonnet 4.5")
        #expect(EnvironmentSummary.modelName("claude-haiku-4-5") == "Haiku 4.5")
        #expect(EnvironmentSummary.modelName("claude-fable-5") == "Fable 5")
        #expect(EnvironmentSummary.modelName("claude-opus-10-0") == "Opus 10.0")
    }

    @Test func anyOtherModelFormShowsAsWritten() {
        for id in [
            "claude-opus-4-1-20250805",
            "claude-sonnet-4-20250514",
            "claude-3-5-sonnet-20241022",
            "claude-opus-5-5[1m]",
            "claude-Opus-5-5",
            "claude-opus",
            "claude--5",
            "opus",
            "gpt-5",
            "",
        ] {
            #expect(EnvironmentSummary.modelName(id) == id)
        }
    }

    @Test func effortAndBrief() {
        #expect(EnvironmentSummary.effortName("high") == "High")
        #expect(EnvironmentSummary.effortName("xhigh") == "Xhigh")
        #expect(EnvironmentSummary.effortName("") == "")

        #expect(summary(cwd: "/a", folders: ["/b"], model: "claude-opus-5-5", effort: "high").brief == "Opus 5.5, high effort, 2 folders")
        #expect(summary(cwd: "/a", model: "my-model").brief == "my-model, 1 folder")
        #expect(summary(effort: "Max").brief == "max effort")
        // The folder work starts in also listed among the others is one folder, not two.
        #expect(summary(cwd: "/a", folders: ["/a", "/b"]).folderCount == 2)
        #expect(summary().brief == "")
    }

    @Test func whatDiffersInPlainWords() {
        #expect(conflict(differs: [.folders, .model]).differences == "folders and model")
        // The starting folder and the other folders are both folders: said once.
        #expect(conflict(differs: [.cwd, .folders, .fastMode, .other]).differences == "folders, fast mode and other settings")
        #expect(conflict(differs: [.target, .worktree, .effort, .name]).differences == "where it runs, worktree, effort and name")
        #expect(conflict(differs: [.unknown("sandbox_mode")]).differences == "sandbox mode")
        #expect(conflict(differs: []).differences == "")
        #expect(EnvironmentSummary.Field(rawValue: "folder_settings") == .folderSettings)
        #expect(EnvironmentSummary.Field(rawValue: "fast_mode") == .fastMode)
        #expect(EnvironmentSummary.Field.folderSettings.rawValue == "folder_settings")
    }
}
