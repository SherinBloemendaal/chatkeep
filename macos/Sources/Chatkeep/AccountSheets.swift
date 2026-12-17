import ChatkeepKit
import SwiftUI

/// `claude accounts cp`: the chats one account lists show up for another account too.
struct CopyAccountChatsSheet: View {
    @State private var from: String
    /// Empty: the account the desktop app is signed in with.
    @State private var to = ""
    @State private var flow = WriteFlow<Report>()
    @Environment(AppModel.self) private var app

    init(from: Account?) {
        _from = State(initialValue: from?.member ?? "")
    }

    private var accounts: [Account] { app.accounts.accounts }

    private var command: WriteCommand<Report>? {
        guard let from = from.trimmedOrNil, from != to else { return nil }
        return CLI.copyAccountChats(from: from, to: to.trimmedOrNil)
    }

    var body: some View {
        WriteSheet(
            title: "Copy chats to another account",
            summary: "",
            applyLabel: "Copy chats",
            command: command,
            flow: flow,
            help: "Makes the chats one desktop app account lists show up for another account too. The chats stay where they are."
        ) {
            Section {
                Picker("From", selection: $from) {
                    Text("Choose an account").tag("")
                    ForEach(accounts) { account in
                        Text(title(account)).tag(account.member)
                    }
                }
                Picker("To", selection: $to) {
                    Text("The signed-in account").tag("")
                    ForEach(accounts.filter { $0.member != from }) { account in
                        Text(title(account)).tag(account.member)
                    }
                }
            }
        }
        .task {
            if !app.accounts.list.hasLoaded { app.accounts.loadAll() }
        }
    }

    private func title(_ account: Account) -> String {
        let label = app.accounts.label(for: account.member)
        let email = account.email.flatMap { $0 == account.label ? nil : " (\($0))" } ?? ""
        return "\(label)\(email), \(account.chats) chats" + (account.signedIn ? ", signed in" : "")
    }
}

/// `claude sync`: run one profile or every profile now.
struct SyncNowSheet: View {
    @State private var profile: String
    @State private var flow = WriteFlow<Report>()
    @Environment(AppModel.self) private var app

    init(profile: String?) {
        _profile = State(initialValue: profile ?? "")
    }

    /// The profile to decide for after this sync: the one it ran, or the first that waits.
    private var profileToDecide: String? {
        let waiting = app.accounts.profilesWithPending
        if let chosen = profile.trimmedOrNil, waiting.contains(chosen) { return chosen }
        return profile.trimmedOrNil == nil ? waiting.first : nil
    }

    var body: some View {
        WriteSheet(
            title: "Sync now",
            summary: "",
            applyLabel: "Sync",
            command: CLI.sync(profile: profile.trimmedOrNil),
            flow: flow,
            previewAutomatically: true,
            help: "Copies chats, scheduled tasks and saved environments between the accounts of a sync profile, so each account has the same. Anything you deleted in one account waits for your decision. Environments change only while the Claude app is quit.",
            fields: {
                Section {
                    Picker("Profile", selection: $profile) {
                        Text("Every profile").tag("")
                        ForEach(app.accounts.profiles.value?.profiles ?? []) { profile in
                            Text(profile.name).tag(profile.name)
                        }
                    }
                }
            },
            extra: { _ in
                if flow.isFinished, let waiting = profileToDecide {
                    let count = app.accounts.waitingCount(in: waiting)
                    HStack(spacing: 10) {
                        Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(Theme.warning)
                        Text("\(app.accounts.waitingWords(in: waiting)) in \(waiting) \(count == 1 ? "needs" : "need") your decision.")
                        Spacer(minLength: 0)
                        Button("Decide…") { app.present(.decideSync(profile: waiting)) }
                            .primaryActionStyle()
                    }
                }
            }
        )
    }
}

/// `claude sync set` (create or replace a profile) and `claude sync add` (add accounts to one).
struct SyncProfileSheet: View {
    let adding: Bool
    let existingName: String?
    @State private var name: String
    @State private var picked: Set<String> = []
    @State private var flow = WriteFlow<Report>()
    @Environment(AppModel.self) private var app

    init(name: String?, adding: Bool) {
        self.adding = adding
        existingName = name
        _name = State(initialValue: name ?? "")
    }

    private var profile: SyncProfiles.Profile? {
        app.accounts.profiles.value?.profiles.first { $0.name == name.trimmedOrNil }
    }

    /// Accounts to choose from. When adding, the ones already in the profile are left out.
    private var choices: [Account] {
        let inProfile = Set(profile?.accounts.map(\.member) ?? [])
        return app.accounts.accounts.filter { !adding || !inProfile.contains($0.member) }
    }

    /// A new or replaced profile needs two accounts to sync between; adding needs one.
    private var command: WriteCommand<Report>? {
        let members = choices.map(\.member).filter(picked.contains)
        guard let name = name.trimmedOrNil, members.count >= (adding ? 1 : 2) else { return nil }
        return adding
            ? CLI.addToSyncProfile(name, accounts: members)
            : CLI.setSyncProfile(name, accounts: members)
    }

    var body: some View {
        WriteSheet(
            title: adding ? "Add accounts to \(name)" : (existingName == nil ? "New sync profile" : "Choose accounts for \(name)"),
            summary: "",
            applyLabel: adding ? "Add" : (existingName == nil ? "Create" : "Save profile"),
            command: command,
            flow: flow,
            help: adding
                ? "The accounts you pick start sharing their chats, scheduled tasks and environments with the profile."
                : "The accounts you pick get the same chats, scheduled tasks and environments.",
            footer: AccountPicking.summary(picked: picked, among: choices)
        ) {
            if existingName == nil {
                Section {
                    LabeledContent("Name") {
                        TextField("Name", text: $name, prompt: Text("everything"))
                            .labelsHidden()
                            .pillField()
                    }
                    if profile != nil {
                        Label("A profile with this name exists. Creating it again replaces its accounts.", systemImage: "exclamationmark.triangle.fill")
                            .foregroundStyle(Theme.warning)
                            .font(.callout)
                    }
                }
            }
            AccountPicker(
                choices: choices,
                picked: $picked,
                help: adding
                    ? "Pick at least one. It gets the same chats, scheduled tasks and environments as the profile."
                    : "Pick at least two. They get the same chats, scheduled tasks and environments.",
                emptyText: adding ? "Every account is already in this profile." : "The desktop app has no accounts on this Mac.",
                label: { app.accounts.label(for: $0.member) }
            )
        }
        .task {
            if !app.accounts.list.hasLoaded { app.accounts.loadAll() }
        }
        .onAppear {
            if !adding, let profile { picked = Set(profile.accounts.map(\.member)) }
        }
    }
}

/// `claude sync rm`: take one account out of a sync profile, or remove the whole profile. It
/// shows its preview first, as every change does.
struct RemoveFromSyncProfileSheet: View {
    let profile: String
    /// The `account/organization` to take out; `nil` removes the profile.
    let member: String?
    @State private var flow = WriteFlow<Report>()
    @Environment(AppModel.self) private var app

    private var title: String {
        guard let member else { return "Remove the profile \u{201C}\(profile)\u{201D}" }
        return "Remove \(app.accounts.label(for: member)) from \(profile)"
    }

    /// What stays as it is, and what stops.
    private var help: String {
        guard let member else {
            return "Its accounts stop syncing with each other. Their chats, scheduled tasks and environments stay as they are."
        }
        let others = app.accounts.profileList.first { $0.name == profile }?.accounts.map(\.member).filter { $0 != member } ?? []
        let stays = "Its chats, scheduled tasks and environments stay as they are."
        guard !others.isEmpty else { return stays }
        // Past two accounts a list of names is too long to read.
        let following = others.count > NameList.named ? "the other \(others.count) accounts" : app.accounts.labels(for: others)
        return "\(stays) It stops following \(following)."
    }

    var body: some View {
        WriteSheet(
            title: title,
            summary: "",
            applyLabel: "Remove",
            command: CLI.removeFromSyncProfile(profile, accounts: member.map { [$0] } ?? []),
            flow: flow,
            previewAutomatically: true,
            help: help,
            destructive: true,
            retriesOnFailure: true,
            fields: {
                if member == nil {
                    Section {
                        NoticeRow(
                            kind: .decide,
                            title: "The choices remembered for it are lost",
                            text: "What you decided in this profile, such as items you chose to keep and environments you keep apart, goes with it. A new profile with these accounts asks again."
                        )
                    }
                }
            },
            extra: { _ in EmptyView() }
        )
        .task {
            if !app.accounts.list.hasLoaded { app.accounts.loadAll() }
        }
    }
}
