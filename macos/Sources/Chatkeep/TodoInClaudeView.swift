import AppKit
import ChatkeepKit
import SwiftUI

/// What to add or remove in Claude itself, per account: chatkeep cannot do it, so each step has
/// what to copy and the page to open.
struct TodoInClaudeView: View {
    let model: ConnectorsModel
    @Environment(AppModel.self) private var app
    /// The cards the user folded or unfolded, by member; the rest follow `TodoFolding`.
    @State private var folding: [String: Bool] = [:]

    var body: some View {
        let todo = model.todo
        content(todo)
            .safeAreaInset(edge: .top, spacing: 0) {
                if let error = model.connectorTodo.error ?? model.pluginTodo.error {
                    BannerStack {
                        ErrorNotice(error: error, retry: refresh) {
                            model.connectorTodo.error = nil
                            model.pluginTodo.error = nil
                        }
                    }
                }
            }
            .pageTitle("To do in Claude", help: "Steps that only you can take in Claude, per account")
            .toolbar {
                ToolbarItem(placement: .primaryAction) {
                    ToolbarIconButton("Refresh", systemImage: "arrow.clockwise", action: refresh)
                }
            }
            .task {
                if !model.hasLoadedTodo { model.loadTodo() }
                // The cards show each account's e-mail address, and whether the Claude app has it open.
                if !app.accounts.list.hasLoaded { app.accounts.loadAll() }
            }
    }

    /// Reads connectors, plugins, the steps in Claude and what the Claude app has open again.
    private func refresh() {
        model.loadAll()
        // What the Claude app has open sets the state of each card.
        app.accounts.loadList()
    }

    @ViewBuilder
    private func content(_ todo: TodoList) -> some View {
        let claudeApp = app.accounts.app
        if model.isLoadingTodo, todo.count == 0 {
            LoadingView(text: "Working out what differs…")
        } else if model.hasLoadedTodo, todo.count == 0, todo.unknownAccounts.isEmpty {
            ContentUnavailableView(
                "Nothing to do in Claude",
                systemImage: "checkmark.circle",
                description: Text("Every account has the same connectors and plugins.")
            )
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 14) {
                    if todo.count > 0 {
                        NoticeBanner(
                            kind: .wait,
                            title: Self.bannerTitle(steps: todo.count, accounts: todo.open.count),
                            text: TodoBanner.text(app: claudeApp)
                        )
                    }
                    let open = todo.open
                    let folds = TodoFolding.folds(open)
                    let unfolded = TodoFolding.initiallyUnfolded(open, openAccount: ClaudeAppOpen.account(claudeApp))
                    ForEach(open) { account in
                        TodoCard(
                            account: account,
                            label: model.label(for: account.member),
                            email: email(of: account),
                            state: TodoAccountState.of(account, app: claudeApp),
                            claudeApp: claudeApp,
                            folding: folds ? Binding(
                                get: { folding[account.member] ?? unfolded.contains(account.member) },
                                set: { folding[account.member] = $0 }
                            ) : nil
                        )
                    }
                    if !todo.unknownAccounts.isEmpty {
                        let names = todo.unknownAccounts.map { model.label(for: $0) }
                        Label(
                            "Not checked: \(NameList.sentence(names)). The Claude app saved no list for them on this Mac.",
                            systemImage: "questionmark.circle"
                        )
                        .foregroundStyle(.secondary)
                        .help(names.formatted(.list(type: .and)))
                    }
                }
                .padding(.horizontal, 16)
                .padding(.vertical, 12)
            }
        }
    }

    /// `4 steps are left for you in Claude`; with cards folded away it also says over how many
    /// accounts: `13 steps are left for you in Claude, in 6 accounts`.
    static func bannerTitle(steps: Int, accounts: Int) -> String {
        let title = steps == 1 ? "1 step is left for you in Claude" : "\(steps) steps are left for you in Claude"
        return accounts > TodoFolding.alwaysUnfolded ? "\(title), in \(accounts) accounts" : title
    }

    private func email(of account: TodoList.Account) -> String? {
        app.accounts.accounts.first { $0.member == account.member }?.email
    }
}

/// The steps of one account. With many accounts a card folds to its header row, and a click on
/// that row folds or unfolds it.
struct TodoCard: View {
    let account: TodoList.Account
    /// Its name as every screen shows it.
    let label: String
    let email: String?
    /// Whether Open in Claude shows this account.
    let state: TodoAccountState
    /// What the Claude app has open; `nil` from an older tool.
    let claudeApp: AccountList.App?
    /// Whether the card shows its steps; `nil` when it does not fold, with one or two accounts.
    var folding: Binding<Bool>?

    private var isUnfolded: Bool { folding?.wrappedValue ?? true }

    var body: some View {
        VStack(spacing: 0) {
            if let folding {
                Button {
                    withAnimation(.snappy) { folding.wrappedValue.toggle() }
                } label: {
                    header
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help(isUnfolded ? "Hide the steps of \(label)" : "Show the steps of \(label)")
                .accessibilityLabel("\(label), \(state.text), \(account.items.count) to do")
                .accessibilityValue(isUnfolded ? "Unfolded" : "Folded")
                .accessibilityHint(isUnfolded ? "Hides the steps" : "Shows the steps")
            } else {
                header
            }
            if isUnfolded {
                ForEach(Array(account.items.enumerated()), id: \.offset) { _, item in
                    Divider()
                    TodoRow(item: item, account: account, label: label, opensThisAccount: state.opensThisAccount)
                        .padding(.horizontal, 12)
                        .padding(.vertical, 9)
                }
            }
        }
        .sectionCard()
    }

    private var header: some View {
        HStack(spacing: 10) {
            if folding != nil {
                Image(systemName: "chevron.right")
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .rotationEffect(.degrees(isUnfolded ? 90 : 0))
                    .frame(width: 12)
                    .accessibilityHidden(true)
            }
            Image(systemName: "person.crop.circle")
                .foregroundStyle(isUnfolded ? Theme.accent : .secondary)
                .accessibilityHidden(true)
            Text(label).font(.headline)
            if let email {
                Text(email).foregroundStyle(.secondary).lineLimit(1)
            }
            if state.opensThisAccount {
                Pill(text: state.text, color: .accentColor)
                    .help(state.help(label: label, app: claudeApp))
            } else {
                Pill(text: state.text, color: Theme.warning, systemImage: "exclamationmark.triangle.fill")
                    .help(state.help(label: label, app: claudeApp))
            }
            Spacer(minLength: 0)
            Text("\(account.items.count) to do").foregroundStyle(.secondary)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 10)
    }
}

/// One step: what to do, why behind the question mark, then the buttons to copy what Claude asks
/// for and to open the page.
struct TodoRow: View {
    let item: TodoList.Item
    let account: TodoList.Account
    /// The name of the account as every screen shows it.
    let label: String
    /// Whether Open in Claude shows this account, so the tooltips need not say to switch first.
    let opensThisAccount: Bool

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: item.kind == .plugin ? "puzzlepiece.extension" : "powerplug")
                .foregroundStyle(item.action == .remove ? Theme.warning : Color.accentColor)
                .frame(width: 18)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 1) {
                HStack(spacing: 4) {
                    Text(item.title)
                    HelpTip(text: "\(item.reason)\n\nWhere: \(item.steps)")
                }
                if let url = item.url {
                    Text(url)
                        .font(.caption)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .help(url)
                }
            }
            Spacer(minLength: 8)
            Button(item.copyAddressTitle) {
                if let url = item.copyableURL { Reveal.copy(url) }
            }
            .secondaryActionStyle()
            .disabled(item.copyableURL == nil)
            .help(copyAddressHelp)
            Button("Open in browser") {
                if let link = item.webLink { NSWorkspace.shared.open(link) }
            }
            .secondaryActionStyle()
            .disabled(item.webLink == nil)
            .help(item.webLink == nil ? "This step has no page on claude.ai to open." : openHelp("Opens the page on claude.ai.", shows: "the account the browser is signed in with"))
            Button("Open in Claude") {
                if let link = item.appLink { NSWorkspace.shared.open(link) }
            }
            .primaryActionStyle()
            .disabled(item.appLink == nil)
            .help(item.appLink == nil ? "This step has no page in the Claude app to open." : openHelp("Opens the page in the Claude app.", shows: "the account the Claude app has open"))
        }
        .controlSize(.small)
        .contextMenu {
            Button("Copy name") { Reveal.copy(item.name) }
        }
    }

    private var copyAddressHelp: String {
        if item.url == nil { return "There is no address to copy for this one." }
        if item.urlMasked { return "Part of this address is hidden because it may hold a secret. Copy it from the account that has it." }
        return "Copy the address, to paste it in Claude"
    }

    private func openHelp(_ what: String, shows whose: String) -> String {
        opensThisAccount ? what : "\(what) It shows \(whose), so switch to \(label) first."
    }
}
