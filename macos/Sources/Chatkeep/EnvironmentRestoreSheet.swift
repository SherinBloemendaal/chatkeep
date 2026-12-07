import ChatkeepKit
import SwiftUI

/// `claude sync restore-environments`: put the newest backup of the environments back. On
/// opening it asks the tool, without changing anything, which backup it would take, so the
/// sheet can say how old it is, or why it cannot run. Restore puts back exactly that backup
/// (`EnvironmentRestoreFlow`).
struct EnvironmentRestoreSheet: View {
    @State private var restore = EnvironmentRestoreFlow()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    private var flow: WriteFlow<EnvironmentRestore> { restore.flow }

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 6) {
                Text("Restore Environments?").font(.title2.weight(.semibold))
                HelpTip(text: "Chatkeep makes a backup before every change it makes to the environments, and Restore puts the newest one back. Restoring once more undoes it.")
            }
            NoticeBanner(
                kind: .decide,
                title: "All the stored data of the Claude app goes back",
                text: "The Claude app keeps the environments of every account in one store, together with more of its own settings. Restore puts all of it back to the moment of the backup, not only the environments."
            )
            content
                .frame(maxWidth: .infinity, alignment: .leading)
            buttons
        }
        .padding(20)
        .frame(width: 460)
        .groundBackground()
        .interactiveDismissDisabled(flow.isBusy)
        .onAppear { check() }
    }

    private func check() {
        restore.check(with: app.runner)
    }

    /// The backup the tool takes, from the preview or the run.
    private var backup: EnvironmentRestore.Backup? { restore.backup }

    private var sentence: String {
        let start = "Puts the environments of every account back as they were before the last change Chatkeep made"
        guard let taken = backup?.takenAt else { return start + "." }
        return start + ", on \(Format.date(taken)) (\(Format.relative(taken)))."
    }

    @ViewBuilder
    private var content: some View {
        if restore.isChecking {
            VStack(alignment: .leading, spacing: 12) {
                Text(sentence).fixedSize(horizontal: false, vertical: true)
                InlineProgress(text: "Looking for the backup…")
            }
        } else {
            stageContent
        }
    }

    @ViewBuilder
    private var stageContent: some View {
        switch flow.stage {
        case .editing, .previewing:
            VStack(alignment: .leading, spacing: 12) {
                Text(sentence).fixedSize(horizontal: false, vertical: true)
                InlineProgress(text: "Looking for the backup…")
            }
        case .previewed, .queueing, .queued:
            VStack(alignment: .leading, spacing: 12) {
                if restore.backupChanged, let words = EnvironmentRestoreRefusal.backupChanged.words {
                    NoticeBanner(kind: .decide, title: words.title, text: words.text)
                }
                Text(sentence).fixedSize(horizontal: false, vertical: true)
                if let problem = restore.restoreProblem {
                    NoticeBanner(kind: .error, title: "Restore cannot run", text: problem)
                }
            }
        case .applying:
            VStack(alignment: .leading, spacing: 12) {
                Text(sentence).fixedSize(horizontal: false, vertical: true)
                InlineProgress(text: "Putting the backup back… Keep the Claude app quit until this is done.")
            }
        case .applied(let response):
            VStack(alignment: .leading, spacing: 12) {
                NoticeBanner(
                    kind: .ok,
                    title: "The environments are restored",
                    text: restoredText
                )
                ForEach(response.data?.report.warnings ?? [], id: \.self) { warning in
                    Label(warning, systemImage: "exclamationmark.triangle.fill")
                        .foregroundStyle(Theme.warning)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        case .failed(let error, _):
            VStack(alignment: .leading, spacing: 12) {
                Text(sentence).fixedSize(horizontal: false, vertical: true)
                refusal(error)
            }
        }
    }

    private var restoredText: String {
        let when = backup?.takenAt.map { "They are back as they were on \(Format.date($0)). " } ?? ""
        return when + "Restoring once more puts back what was there until now."
    }

    @ViewBuilder
    private func refusal(_ error: ChatkeepError) -> some View {
        let refusal = EnvironmentRestoreRefusal(error)
        if let words = refusal.words {
            NoticeBanner(kind: [.appRunning, .storageInUse].contains(refusal) ? .wait : .error, title: words.title, text: words.text)
        } else {
            ErrorBanner(error: error)
        }
    }

    private var buttons: some View {
        GlassGroup(spacing: 8) {
            HStack(spacing: 8) {
                if case .failed = flow.stage, !restore.isChecking {
                    Button("Try Again") { check() }
                        .secondaryActionStyle()
                        .help("Ask again whether the backup can be put back")
                }
                Spacer(minLength: 0)
                if flow.isFinished {
                    Button("Done") { dismiss() }
                        .primaryActionStyle()
                        .keyboardShortcut(.defaultAction)
                } else {
                    Button("Cancel", role: .cancel) { dismiss() }
                        .secondaryActionStyle()
                        .keyboardShortcut(.cancelAction)
                        .disabled(flow.isBusy)
                    Button("Restore") {
                        restore.restore(with: app.runner) { app.dataChanged() }
                    }
                    .primaryActionStyle()
                    .disabled(restoreProblem != nil)
                    .keyboardShortcut(restoreProblem == nil ? .defaultAction : nil)
                    .help(restoreProblem ?? "Put the backup back")
                }
            }
            .controlSize(.large)
        }
    }

    /// Why Restore cannot be chosen; `nil` when it can. After the preview it needs the id and
    /// the time of the backup, or the sheet cannot say what goes back.
    private var restoreProblem: String? {
        if restore.isChecking { return "Looking for the backup…" }
        return switch flow.stage {
        case .previewed:
            restore.restoreProblem
        case .failed(let error, _):
            EnvironmentRestoreRefusal(error).words?.title ?? error.message
        case .applying:
            "Putting the backup back…"
        case .applied, .queueing, .queued:
            "The backup is put back."
        case .editing, .previewing:
            "Looking for the backup…"
        }
    }
}
