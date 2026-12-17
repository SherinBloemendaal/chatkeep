import ChatkeepKit
import SwiftUI

/// A toolbar button as the Queue and History screens have them: an icon only, its name as
/// tooltip and for VoiceOver. One that cannot be used right now stays, switched off, with the
/// reason as tooltip.
struct ToolbarIconButton: View {
    let title: String
    let systemImage: String
    /// Why it cannot be used right now; `nil` when it can.
    var problem: String?
    let action: () -> Void

    init(_ title: String, systemImage: String, problem: String? = nil, action: @escaping () -> Void) {
        self.title = title
        self.systemImage = systemImage
        self.problem = problem
        self.action = action
    }

    var body: some View {
        Button(title, systemImage: systemImage, action: action)
            .labelStyle(.iconOnly)
            .disabled(problem != nil)
            .help(problem ?? title)
            .accessibilityLabel(title)
            .accessibilityHint(problem ?? "")
    }
}

/// The filter of a screen: one icon with a menu of the choices. Next to the icon stands the
/// choice, but only while it is not All, so a filtered list never passes for the whole list.
struct ToolbarFilterMenu<Filter: ToolbarFilter>: View {
    @Binding var selection: Filter

    var body: some View {
        Menu {
            Picker(selection.spoken, selection: $selection) {
                ForEach(Filter.allCases) { Text($0.title).tag($0) }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        } label: {
            if let text = selection.shownText {
                Label(text, systemImage: "line.3.horizontal.decrease.circle.fill")
                    .labelStyle(.titleAndIcon)
                    .foregroundStyle(.tint)
            } else {
                Label("Show", systemImage: "line.3.horizontal.decrease.circle")
                    .labelStyle(.iconOnly)
            }
        }
        .menuIndicator(.hidden)
        .fixedSize()
        .help(selection.spoken)
        .accessibilityLabel(selection.spoken)
    }
}

/// Sync Now: one round button with the sync icon, apart from the other tools.
struct SyncNowToolbarButton: View {
    /// Why it cannot be used right now; `nil` when it can.
    let problem: String?
    let action: () -> Void

    var body: some View {
        Button("Sync now", systemImage: "arrow.triangle.2.circlepath", action: action)
            .labelStyle(.iconOnly)
            .buttonBorderShape(.circle)
            .primaryActionStyle()
            .disabled(problem != nil)
            .help(problem ?? "Sync now")
            .accessibilityLabel("Sync now")
            .accessibilityHint(problem ?? "")
    }
}
