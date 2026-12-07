import ChatkeepKit
import SwiftUI

/// A form label with its explanation behind a question mark, so no help text stands under the
/// field.
struct HelpLabel: View {
    let title: String
    let help: String

    var body: some View {
        HStack(spacing: 4) {
            Text(title)
            HelpTip(text: help)
        }
    }
}

/// Who a change to this Mac reaches: every account, by name.
struct AffectedAccounts: View {
    let accounts: [String]
    /// The `claude` program that carries the change out.
    var program: String?

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if let program {
                VStack(alignment: .leading, spacing: 4) {
                    Text("The claude that runs it").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    Text(Format.path(program))
                        .font(.callout.monospaced())
                        .textSelection(.enabled)
                        .lineLimit(2)
                        .truncationMode(.middle)
                        .help(program)
                }
            }
            if !accounts.isEmpty {
                VStack(alignment: .leading, spacing: 6) {
                    Text("Accounts on this Mac it reaches").font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                    FlowingPills(texts: accounts)
                }
            }
        }
    }
}

/// Pills that wrap over as many lines as they need.
struct FlowingPills: View {
    let texts: [String]

    var body: some View {
        ViewThatFits(in: .horizontal) {
            HStack(spacing: 6) { pills }
            VStack(alignment: .leading, spacing: 6) { pills }
        }
    }

    private var pills: some View {
        ForEach(texts, id: \.self) { Pill(text: $0, color: .secondary, systemImage: "person.crop.circle") }
    }
}

/// `claude plugins make-local`: install a plugin of an account in Claude Code for every account.
struct MakePluginLocalSheet: View {
    let plugin: Plugin
    @State private var source: PluginSource?
    @State private var flow = WriteFlow<PluginReport>()

    init(plugin: Plugin) {
        self.plugin = plugin
        _source = State(initialValue: plugin.sources.first)
    }

    /// The user only chooses when there is a choice; else the tool takes the one there is.
    private var hasChoice: Bool { plugin.sources.count > 1 }

    var body: some View {
        WriteSheet(
            title: "Install \(plugin.title) in Claude Code",
            summary: "",
            applyLabel: "Install",
            command: CLI.makePluginLocal(plugin.key, from: hasChoice ? source : nil),
            flow: flow,
            previewAutomatically: true,
            help: "Every account on this Mac can then use it in Claude Code and in the Code tab of the Claude app. Chat and Cowork keep using the plugins of the account.",
            applyingText: "Installing it in Claude Code…",
            retriesOnFailure: true
        ) {
            if !hasChoice, let only = plugin.sources.first {
                Section {
                    LabeledContent {
                        Text(Self.place(only, of: plugin))
                            .foregroundStyle(.secondary)
                            .textSelection(.enabled)
                    } label: {
                        HelpLabel(title: "Install from", help: Self.title(only))
                    }
                }
            }
            if hasChoice {
                Section {
                    Picker(selection: $source) {
                        ForEach(plugin.sources, id: \.self) { source in
                            Text(Self.title(source)).tag(PluginSource?.some(source))
                        }
                    } label: {
                        HelpLabel(
                            title: "Install from",
                            help: "From its marketplace, Claude Code can update it later. The copy on this Mac is the version the account has now; use it when the marketplace does not offer the plugin."
                        )
                    }
                }
            }
        } extra: { response in
            if let report = response.data {
                AffectedAccounts(accounts: report.affectedAccounts, program: report.claudeCommand)
            }
        }
    }

    /// Where it comes from, in the words the plugin list uses: its marketplace by name.
    static func place(_ source: PluginSource, of plugin: Plugin) -> String {
        switch source {
        case .upstream: plugin.marketplace ?? title(source)
        case .cached, .unknown: title(source)
        }
    }

    static func title(_ source: PluginSource) -> String {
        switch source {
        case .upstream: "Its marketplace"
        case .cached: "The copy on this Mac"
        case .unknown(let raw): raw
        }
    }
}

/// `claude plugins remove-local`: uninstall a plugin from Claude Code again.
struct RemoveLocalPluginSheet: View {
    let plugin: Plugin
    @State private var flow = WriteFlow<PluginReport>()

    var body: some View {
        WriteSheet(
            title: "Remove \(plugin.title) from Claude Code?",
            summary: "",
            applyLabel: "Remove",
            command: CLI.removeLocalPlugin(plugin.local?.id ?? plugin.key),
            flow: flow,
            previewAutomatically: true,
            help: "It goes out of Claude Code on this Mac. The accounts that have it in Claude keep it.",
            applyingText: "Removing it from Claude Code…",
            destructive: true
        ) {
            EmptyView()
        } extra: { response in
            if let report = response.data {
                AffectedAccounts(accounts: report.affectedAccounts, program: report.claudeCommand)
            }
        }
    }
}
