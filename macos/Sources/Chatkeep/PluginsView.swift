import ChatkeepKit
import SwiftUI

/// Which account has which plugin, counted in one column with every account of the selected one
/// under the table, and what is installed in Claude Code on this Mac.
struct PluginsView: View {
    @Bindable var model: ConnectorsModel
    @Environment(AppModel.self) private var app

    static let pageHelp = """
    Account plugins belong to one account and are kept by Anthropic. Chatkeep cannot change them. It shows the plugin list the Claude app saved for each account on this Mac. Unknown means the app saved no list for that account.

    Local means installed in Claude Code on this Mac. That works under every account in Claude Code and in the Code tab of the Claude app. Chat and Cowork keep using the plugins of the account.

    Make Local installs a plugin there. What has to change in an account itself is listed under To Do in Claude.
    """

    var body: some View {
        content
            .safeAreaInset(edge: .top, spacing: 0) {
                if model.pluginList.error != nil || model.pluginList.hasLoaded {
                    BannerStack {
                        if let error = model.pluginList.error {
                            ErrorNotice(error: error, retry: { model.loadAll() }, dismiss: { model.pluginList.error = nil })
                        }
                        if model.pluginList.hasLoaded {
                            LocalBanners(
                                model: model,
                                noun: "plugins",
                                notInEveryAccount: model.pluginList.value?.notInEveryAccount,
                                isSame: isSame
                            )
                        }
                    }
                }
            }
            .pageTitle("Plugins", help: Self.pageHelp)
            .toolbar { toolbar }
            .task {
                if !model.pluginList.hasLoaded { model.loadAll() }
            }
    }

    /// Every account that can be told has every plugin.
    private var isSame: Bool {
        guard let list = model.pluginList.value else { return false }
        return !list.plugins.isEmpty && list.notInEveryAccount == 0 && list.accounts.allSatisfy(\.known)
    }

    @ViewBuilder
    private var content: some View {
        if model.pluginList.isLoading, model.plugins.isEmpty {
            LoadingView(text: "Reading plugins…")
        } else if model.pluginList.hasLoaded, model.plugins.isEmpty {
            ContentUnavailableView(
                "No Plugins",
                systemImage: "puzzlepiece.extension",
                description: Text("No account has a plugin the Claude app saved on this Mac, and Claude Code has none installed.")
            )
        } else {
            VStack(spacing: 0) {
                table
                    .sectionTableStyle()
                if let plugin = model.selectedPlugin {
                    AccountStrip(
                        title: plugin.title,
                        entries: entries(of: plugin),
                        noAccounts: "Installed in Claude Code on this Mac. It belongs to no account."
                    ) { entry in
                        entry.mark == .unknown ? "Unknown: the Claude app saved no plugin list for \(entry.name) on this Mac." : nil
                    }
                }
            }
            .tableSection()
        }
    }

    /// Every account and how it holds the plugin.
    private func entries(of plugin: Plugin) -> [AccountEntry] {
        (model.pluginList.value?.accounts ?? []).map { AccountEntry(model.label(for: $0.member), plugin.presence(in: $0).mark) }
    }

    private var table: some View {
        Table(model.plugins, selection: $model.pluginSelection) {
            TableColumn("Plugin") { plugin in
                Text(plugin.title)
            }
            .width(min: 120, ideal: 180)
            TableColumn("From") { plugin in
                if plugin.isUploaded {
                    Text("Uploaded")
                        .foregroundStyle(.secondary)
                        .help("An account uploaded this plugin itself. It comes from no marketplace.")
                } else {
                    Text(plugin.marketplace ?? "")
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .help(plugin.upstreamUrl ?? plugin.marketplace ?? "")
                }
            }
            .width(min: 120, ideal: 220)
            TableColumn("Accounts") { plugin in
                AccountTallyCell(tally: AccountTally(entries(of: plugin)))
            }
            .width(min: 150, ideal: 220)
            TableColumn("Local on This Mac") { plugin in
                LocalPluginCell(plugin: plugin)
            }
            .width(min: 120, ideal: 150)
        }
        .contextMenu(forSelectionType: Plugin.ID.self) { ids in
            if let plugin = model.plugins.first(where: { ids.contains($0.id) }) {
                let make = model.makeLocalProblem(for: plugin)
                let remove = model.removeLocalProblem(for: plugin)
                let copy = ConnectorsModel.copyAddressProblem(for: plugin)
                Button(MenuTitle.make("Make Local…", unavailable: make)) { app.present(.makePluginLocal(plugin)) }
                    .disabled(make != nil)
                Button(MenuTitle.make("Remove Local…", unavailable: remove)) { app.present(.removeLocalPlugin(plugin)) }
                    .disabled(remove != nil)
                Divider()
                Button("Copy Name") { Reveal.copy(plugin.title) }
                Button(MenuTitle.make("Copy Marketplace Address", unavailable: copy)) {
                    if let url = plugin.upstreamUrl { Reveal.copy(url) }
                }
                .disabled(copy != nil)
            }
        }
    }

    @ToolbarContentBuilder
    private var toolbar: some ToolbarContent {
        ToolbarItemGroup(placement: .primaryAction) {
            ToolbarIconButton(
                "Make Local",
                systemImage: "arrow.down.to.line",
                problem: model.makeLocalToolbarProblem(on: .plugins)
            ) {
                model.makeLocal(on: .plugins, in: app)
            }
            ToolbarIconButton("Remove Local", systemImage: "trash", problem: model.removeLocalProblem(on: .plugins)) {
                model.removeLocal(on: .plugins, in: app)
            }
            ToolbarIconButton(
                "Copy Marketplace Address",
                systemImage: "doc.on.doc",
                problem: model.copyAddressProblem(on: .plugins)
            ) {
                if let address = model.selectedAddress(on: .plugins) { Reveal.copy(address) }
            }
            ToolbarIconButton("Refresh", systemImage: "arrow.clockwise") { model.loadAll() }
        }
    }
}

/// Whether a plugin is installed in Claude Code on this Mac, and switched on.
struct LocalPluginCell: View {
    let plugin: Plugin

    var body: some View {
        if let local = plugin.local {
            if local.enabled {
                Pill(text: "Installed", color: .green, systemImage: "checkmark")
                    .help("Installed in Claude Code as \(local.id)\(local.version.map { ", version \($0)" } ?? ""). Ready under every account in Claude Code and in the Code tab of the Claude app.")
            } else {
                Pill(text: "Switched off", color: .secondary)
                    .help("Installed, but switched off in Claude Code. Switch it on there with /plugin.")
            }
        } else {
            Text("Not local").foregroundStyle(.secondary)
        }
    }
}
