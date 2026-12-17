import ChatkeepKit
import SwiftUI

/// A sheet around one write command: its form on top, the preview or result below.
struct WriteSheet<Payload: ReportPayload, Fields: View, Extra: View>: View {
    let title: String
    let summary: String
    let applyLabel: String
    /// `nil` while the form is not complete.
    let command: WriteCommand<Payload>?
    var flow: WriteFlow<Payload>
    var previewAutomatically = false
    /// A condition worth knowing before the run, in a line under the summary.
    var note: String?
    /// What the change does, behind a question mark next to the title. A sheet that gives this
    /// leaves `summary` empty, so no line stands under the title.
    var help: String?
    /// What shows while the change runs, when it is not the usual text about keeping the tools
    /// closed.
    var applyingText: String?
    /// The change takes something away, so its button is red.
    var destructive = false
    /// A short text at the bottom left, in line with the buttons, such as `2 of 3 chosen`.
    var footer: String?
    /// Why Preview and Apply cannot run while `command` is `nil`, for their tooltip.
    var incompleteReason: String?
    /// The title once the change is made, when it says what happened.
    var finishedTitle: String?
    /// Whether the line that asks to choose Preview shows before a preview.
    var showsEditingHint = true
    /// After a failure: Try Again, which previews again, in place of Back, Preview and Apply.
    var retriesOnFailure = false
    /// Show in Activity next to Done, once the change is made.
    var showsActivity = false
    /// What shows once the change is made, in place of the report.
    var appliedContent: ((Response<Payload>) -> AnyView)?
    @ViewBuilder var fields: () -> Fields
    /// What a payload shows beyond its report, such as the chats of a split.
    @ViewBuilder var extra: (Response<Payload>) -> Extra

    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    private var isStale: Bool {
        flow.previewResponse != nil && flow.previewed != command
    }

    /// The fields and the outcome share one scrolling form, so no field is ever squeezed out of
    /// sight by a long preview; the title and the buttons stay put above and below it.
    var body: some View {
        VStack(spacing: 0) {
            VStack(alignment: .leading, spacing: 4) {
                HStack(spacing: 6) {
                    Text(flow.isFinished ? finishedTitle ?? title : title).font(.title2.weight(.semibold))
                    if let help { HelpTip(text: help) }
                }
                if !summary.isEmpty {
                    Text(summary)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
                if let note {
                    Text(note)
                        .font(.callout)
                        .foregroundStyle(.secondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding([.horizontal, .top], 20)
            .padding(.bottom, 4)

            ScrollViewReader { proxy in
                Form {
                    Group {
                        fields()
                    }
                    .disabled(flow.isBusy || flow.isFinished)
                    if showsOutcome {
                        Section {
                            outcome
                                .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .id(Self.outcomeID)
                    }
                }
                .groundedForm()
                .onChange(of: stageName) {
                    withAnimation(.smooth) { proxy.scrollTo(Self.outcomeID, anchor: .top) }
                }
            }
            .frame(maxHeight: .infinity)

            buttons
                .padding(.horizontal, 20)
                .padding(.vertical, 14)
        }
        .frame(minWidth: 560, idealWidth: 640, maxWidth: .infinity, minHeight: 440, idealHeight: 640, maxHeight: .infinity)
        .groundBackground()
        .interactiveDismissDisabled(flow.isBusy)
        .onAppear {
            if previewAutomatically, let command { flow.preview(command, with: app.runner) }
        }
    }

    private static var outcomeID: String { "outcome" }

    /// Before a preview there is nothing to show when the hint is left out.
    private var showsOutcome: Bool {
        if case .editing = flow.stage { return showsEditingHint }
        return true
    }

    /// Which stage the flow is in, without its data, to follow changes.
    private var stageName: String {
        switch flow.stage {
        case .editing: "editing"
        case .previewing: "previewing"
        case .previewed: "previewed"
        case .applying: "applying"
        case .applied: "applied"
        case .failed: "failed"
        case .queueing: "queueing"
        case .queued: "queued"
        }
    }

    @ViewBuilder
    private var outcome: some View {
        switch flow.stage {
        case .editing:
            hint(Fields.self == EmptyView.self
                ? "Choose Preview to see what will change. Nothing changes yet."
                : (command == nil ? "Fill in the fields above, then choose Preview." : "Choose Preview to see what will change. Nothing changes yet."))
        case .previewing:
            InlineProgress(text: "Checking what would change…") { flow.stopPreview() }
        case .previewed(let response):
            VStack(alignment: .leading, spacing: 14) {
                if isStale {
                    Label("The settings changed since this preview. Preview again before you apply.", systemImage: "arrow.triangle.2.circlepath")
                        .foregroundStyle(Theme.warning)
                }
                ReportList(response: response, heading: "Preview: nothing has changed yet")
                extra(response)
            }
        case .applying:
            InlineProgress(text: applyingText ?? "Making the changes… Keep Cursor and Claude Code closed until this is done.")
        case .applied(let response):
            if let appliedContent {
                appliedContent(response)
            } else {
                VStack(alignment: .leading, spacing: 14) {
                    ReportList(response: response, heading: "Done")
                    extra(response)
                }
            }
        case .failed(let error, let whilePreviewing):
                VStack(alignment: .leading, spacing: 14) {
                    ErrorBanner(error: error)
                    if error.kind == .toolRunning {
                        Text(queueExplanation)
                            .foregroundStyle(.secondary)
                            .fixedSize(horizontal: false, vertical: true)
                        if flow.queueOfferIsStale(for: command) {
                            Label("The settings changed since the preview. Preview again to queue this change.", systemImage: "arrow.triangle.2.circlepath")
                                .foregroundStyle(Theme.warning)
                        }
                    }
                    let done = error.partialResults(as: Payload.self)
                    if !done.isEmpty {
                        let partial = Response(command: error.command ?? "", dryRun: whilePreviewing, results: done)
                        ReportList(response: partial, heading: whilePreviewing ? "What could be checked" : "What happened before it stopped")
                        extra(partial)
                    }
                }
        case .queueing:
            InlineProgress(text: "Adding to the queue…")
        case .queued(let entry):
            VStack(alignment: .leading, spacing: 8) {
                Label("Added to the queue", systemImage: "tray.and.arrow.down.fill")
                    .font(.headline)
                    .foregroundStyle(Theme.accent)
                Text(queuedText(entry))
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                ForEach(entry?.warnings ?? [], id: \.self) { warning in
                    Label(warning, systemImage: "exclamationmark.triangle").foregroundStyle(Theme.warning)
                }
            }
        }
    }

    /// Glass buttons: the next step is prominent, in the accent colour (Preview until there is a fresh preview,
    /// then Apply; Add to Queue when a tool blocked the change), the rest plain glass.
    @ViewBuilder
    private var buttons: some View {
        GlassGroup(spacing: 8) {
            HStack(spacing: 8) {
                if isFailed, !retriesOnFailure {
                    Button("Back") { flow.reset() }
                        .secondaryActionStyle()
                        .help("Change the fields and try again")
                }
                if let footer {
                    Text(footer)
                        .foregroundStyle(.secondary)
                        .monospacedDigit()
                        .lineLimit(1)
                }
                Spacer(minLength: 0)
                if flow.isFinished {
                    if showsActivity {
                        Button("Show in Activity") {
                            app.screen = .activity
                            dismiss()
                        }
                        .secondaryActionStyle()
                        .help("See every change of the sync in Activity")
                    }
                    Button("Done") { dismiss() }
                        .primaryActionStyle()
                        .keyboardShortcut(.defaultAction)
                } else {
                    Button("Cancel", role: .cancel) { dismiss() }
                        .secondaryActionStyle()
                        .keyboardShortcut(.cancelAction)
                        .disabled(flow.isBusy)
                    if let queueArguments {
                        Button("Add to queue", systemImage: "tray.and.arrow.down") {
                            flow.addToQueue(queueArguments, with: app.runner) { app.dataChanged() }
                        }
                        .primaryActionStyle()
                        .help("Store this change and run it later from the Queue, once Cursor and Claude Code are closed")
                    }
                    if isFailed, retriesOnFailure {
                        Button("Try again") {
                            if let command { flow.preview(command, with: app.runner) }
                        }
                        .actionStyle(prominent: queueArguments == nil)
                        .disabled(command == nil)
                        .keyboardShortcut(.defaultAction)
                        .help(command == nil ? incompleteReason ?? "Fill in the fields first." : "Check again what will change. Nothing changes yet.")
                    } else {
                        Button("Preview") {
                            if let command { flow.preview(command, with: app.runner) }
                        }
                        .actionStyle(prominent: !canApply && queueArguments == nil)
                        .disabled(command == nil || flow.isBusy)
                        .keyboardShortcut(canApply ? nil : .defaultAction)
                        .help(command == nil ? incompleteReason ?? "Fill in the fields first." : "See what will change. Nothing changes yet.")
                        Button(applyLabel, role: destructive ? .destructive : nil) {
                            flow.apply(with: app.runner) { app.dataChanged() }
                        }
                        .actionStyle(prominent: canApply, destructive: destructive)
                        .disabled(!canApply)
                        .keyboardShortcut(canApply ? .defaultAction : nil)
                        .help(command == nil ? incompleteReason ?? "Fill in the fields first." : "Make the changes shown in the preview")
                    }
                }
            }
            .controlSize(.large)
        }
    }

    private var isFailed: Bool {
        if case .failed = flow.stage { return true }
        return false
    }

    private var canApply: Bool {
        flow.previewResponse != nil && !isStale && !flow.isBusy
    }

    /// What to queue after `tool_running`: exactly the command that was tried, or nothing when
    /// the fields changed since a blocked preview.
    private var queueArguments: [String]? {
        flow.queueArguments(for: command)
    }

    private var queueExplanation: String {
        if queueArguments == nil, !flow.queueOfferIsStale(for: command) {
            return "Close Cursor and Claude Code (and the Claude desktop app), then try again."
        }
        return "Cursor or Claude Code is still open, so nothing was changed. Close it and try again, or add this change to the queue and run the queue later."
    }

    private func queuedText(_ entry: QueueEntry?) -> String {
        let place = entry?.position.map { "It is number \($0) in line. " } ?? ""
        return place + "Close Cursor and Claude Code, then open Queue and choose Run queue."
    }

    private func hint(_ text: String) -> some View {
        Text(text)
            .foregroundStyle(.secondary)
    }
}

extension WriteSheet where Extra == EmptyView {
    init(
        title: String,
        summary: String,
        applyLabel: String,
        command: WriteCommand<Payload>?,
        flow: WriteFlow<Payload>,
        previewAutomatically: Bool = false,
        help: String? = nil,
        footer: String? = nil,
        @ViewBuilder fields: @escaping () -> Fields
    ) {
        self.init(
            title: title,
            summary: summary,
            applyLabel: applyLabel,
            command: command,
            flow: flow,
            previewAutomatically: previewAutomatically,
            help: help,
            footer: footer,
            fields: fields,
            extra: { _ in EmptyView() }
        )
    }
}

// MARK: - Reports

/// The reports of one run, one block per tool.
struct ReportList<Payload: ReportPayload>: View {
    let response: Response<Payload>
    let heading: String

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text(heading).font(.headline)
            if response.results.isEmpty {
                Text("Nothing to do.").foregroundStyle(.secondary)
            }
            ForEach(Array(response.results.enumerated()), id: \.offset) { _, result in
                ReportView(report: result.data.report, tool: result.tool)
            }
        }
    }
}

/// What one write changed, left alone and warned about.
struct ReportView: View {
    let report: Report
    let tool: Tool?

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 8) {
                if let tool { ToolTag(tool: tool) }
                Text(report.title).fontWeight(.medium)
            }
            if report.isEmpty, report.warnings.isEmpty {
                Text("Nothing to change.").foregroundStyle(.secondary)
            }
            lines(report.warnings, title: "Warnings", symbol: "exclamationmark.triangle.fill", color: Theme.warning)
            lines(report.applied, title: "Changes", symbol: "checkmark.circle.fill", color: Theme.accent)
            lines(report.skipped, title: "Left alone", symbol: "minus.circle", color: .secondary)
            if !report.rewrittenKeys.isEmpty {
                DisclosureGroup("\(report.rewrittenKeys.count) Cursor storage keys rewritten") {
                    Text(report.rewrittenKeys.joined(separator: "\n"))
                        .font(.caption.monospaced())
                        .textSelection(.enabled)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                .font(.callout)
            }
        }
        .padding(12)
        .frame(maxWidth: .infinity, alignment: .leading)
        .sectionCard()
    }

    @ViewBuilder
    private func lines(_ lines: [String], title: String, symbol: String, color: Color) -> some View {
        if !lines.isEmpty {
            VStack(alignment: .leading, spacing: 4) {
                Text(title).font(.caption.weight(.semibold)).foregroundStyle(.secondary)
                ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                    Label {
                        Text(line)
                            .font(.callout)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    } icon: {
                        Image(systemName: symbol).foregroundStyle(color)
                    }
                }
            }
        }
    }
}
