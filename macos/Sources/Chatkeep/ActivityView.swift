import ChatkeepKit
import SwiftUI

@Observable
final class ActivityModel {
    let runner: ChatkeepRunner
    let log = Loadable<SyncLog>()
    var filter = ActivityFilter.all

    init(runner: ChatkeepRunner) {
        self.runner = runner
    }

    func load() {
        log.load(CLI.syncLog(last: 200), with: runner) { $0.data }
    }

    /// The rows that show, newest first.
    var rows: [SyncLog.Entry] {
        log.value.map(filter.rows) ?? []
    }
}

/// Every change Chatkeep made in the accounts, newest first, with the part it was about.
struct ActivityView: View {
    @Bindable var model: ActivityModel
    @Environment(AppModel.self) private var app

    private struct Row: Identifiable {
        let id: Int
        let entry: SyncLog.Entry
    }

    var body: some View {
        content
            .safeAreaInset(edge: .bottom, spacing: 0) {
                if let error = model.log.error {
                    ErrorBanner(error: error) { model.log.error = nil }
                        .padding(10)
                }
            }
            .toolbar {
                ToolbarItemGroup(placement: .primaryAction) {
                    ToolbarFilterMenu(selection: $model.filter)
                    ToolbarIconButton("Refresh", systemImage: "arrow.clockwise") { model.load() }
                }
            }
            .task {
                if !model.log.hasLoaded { model.load() }
                // The Account column shows names, which the accounts list knows.
                if !app.accounts.list.hasLoaded { app.accounts.loadAll() }
            }
    }

    @ViewBuilder
    private var content: some View {
        let rows = model.rows.enumerated().map { Row(id: $0.offset, entry: $0.element) }
        if model.log.isLoading, !model.log.hasLoaded {
            LoadingView(text: "Reading activity…")
        } else if model.log.hasLoaded, rows.isEmpty {
            ContentUnavailableView(
                model.filter.emptyTitle,
                systemImage: symbol(model.filter),
                description: Text(model.filter.emptyText)
            )
        } else {
            Table(rows) {
                TableColumn("When") { row in
                    Text(Format.date(row.entry.at)).foregroundStyle(.secondary)
                }
                .width(min: 110, ideal: 150)
                TableColumn("What") { row in
                    Pill(text: Self.action(row.entry.action), color: Self.color(row.entry.action))
                }
                .width(min: 80, ideal: 100)
                TableColumn("Part") { row in
                    if let part = row.entry.part {
                        Pill(text: part.label, color: .secondary)
                    } else if let kind = row.entry.shownKind {
                        // A part this version of the app does not know, as the tool wrote it.
                        Pill(text: kind.rawValue, color: .secondary)
                    }
                }
                .width(min: 80, ideal: 100)
                // Every part shares this column, so it holds the name of what changed.
                TableColumn("Name") { row in
                    Text(row.entry.title ?? row.entry.chat.map(Format.shortID) ?? "")
                        .lineLimit(1)
                        .help(row.entry.changed.isEmpty ? (row.entry.title ?? "") : "Changed: \(row.entry.changed.joined(separator: ", "))")
                }
                .width(min: 180, ideal: 320)
                TableColumn("Account") { row in
                    Text(app.accounts.label(for: row.entry.account)).foregroundStyle(.secondary)
                }
                .width(min: 90, ideal: 130)
                TableColumn("Profile") { row in
                    Text(row.entry.profile ?? "").foregroundStyle(.secondary)
                }
                .width(min: 70, ideal: 100)
                TableColumn("By") { row in
                    Text(row.entry.source.map(Self.source) ?? "")
                }
                .width(min: 60, ideal: 90)
                TableColumn("Times") { row in
                    Text(row.entry.times > 1 ? "\(row.entry.times)×" : "").monospacedDigit().foregroundStyle(.secondary)
                }
                .width(50)
            }
            .sectionTable()
        }
    }

    /// The icon the sidebar gives the screen of the part.
    private func symbol(_ filter: ActivityFilter) -> String {
        switch filter {
        case .all: Screen.activity.systemImage
        case .part(.chats): Screen.chats.systemImage
        case .part(.tasks): Screen.tasks.systemImage
        case .part(.environments): Screen.environments.systemImage
        case .part(.connectors): Screen.connectors.systemImage
        case .part(.plugins): Screen.plugins.systemImage
        }
    }

    static func source(_ source: SyncLog.Entry.Source) -> String {
        switch source {
        case .manual: "You"
        case .watch: "Background"
        case .unknown(let raw): raw
        }
    }

    static func action(_ action: SyncLog.Entry.Action) -> String {
        switch action {
        case .add: "Added"
        case .update: "Updated"
        case .remove: "Removed"
        case .keep: "Kept"
        case .note: "Note"
        case .makeLocal: "Made local"
        case .removeLocal: "Removed local"
        case .unknown(let raw): raw.replacingOccurrences(of: "_", with: " ")
        }
    }

    static func color(_ action: SyncLog.Entry.Action) -> Color {
        switch action {
        case .add: .green
        case .update: .accentColor
        case .remove, .removeLocal: Theme.failure
        case .keep: .secondary
        case .note: Theme.warning
        case .makeLocal: Theme.accent
        case .unknown: .secondary
        }
    }
}
