import ChatkeepKit
import SwiftUI

/// The sidebar: the screens of `Screen`, in their groups, with a count where something waits.
/// It is the split view's own sidebar with the system's list, selection and fold button; the app
/// draws no background, material or divider of its own for it.
///
/// Activity and Maintenance are pinned under the list, so the list's own arrow keys never reach
/// them. The sidebar's own key handling (`Screen.arrowKey(from:below:)`) moves across that edge
/// and between the pinned rows; it only sees keys while the sidebar has the keyboard focus, so a
/// sheet or another window in front keeps its arrow keys.
struct Sidebar: View {
    @Bindable var app: AppModel

    var body: some View {
        let counts = app.sidebarCounts
        List(selection: Binding(get: { app.screen }, set: { if let screen = $0 { app.screen = screen } })) {
            ForEach(Screen.Group.allCases.filter { $0 != .pinned }, id: \.self) { group in
                Section {
                    ForEach(Screen.screens(in: group)) { screen in
                        SidebarRow(screen: screen, badge: counts.badge(for: screen))
                            .tag(screen)
                    }
                } header: {
                    if let heading = group.heading {
                        Text(heading)
                    }
                }
            }
        }
        .onKeyPress(keys: [.downArrow, .upArrow]) { press in
            arrowKey(below: press.key == .downArrow, withModifier: !press.modifiers.intersection([.command, .option, .control, .shift]).isEmpty)
        }
        .safeAreaInset(edge: .bottom, spacing: 0) {
            // Pinned at the bottom, whatever the height of the window.
            VStack(spacing: 2) {
                ForEach(Screen.screens(in: .pinned)) { screen in
                    PinnedSidebarRow(screen: screen, badge: counts.badge(for: screen), isSelected: app.screen == screen) {
                        app.screen = screen
                    }
                }
            }
            .padding(.horizontal, 10)
            .padding(.bottom, 10)
        }
    }
}

extension Sidebar {
    /// Moves across the edge between the list and the pinned rows, and between those; inside
    /// the list the list's own arrow keys do the work. Down on the last row does nothing.
    /// With a modifier key held the key is left alone.
    private func arrowKey(below: Bool, withModifier: Bool) -> KeyPress.Result {
        switch Screen.arrowKey(from: app.screen, below: below, withModifier: withModifier) {
        case .list:
            return .ignored
        case .move(let screen):
            app.screen = screen
            return .handled
        case .stay:
            return .handled
        }
    }
}

/// One row of the sidebar list. The tag goes on the row from outside: a modifier after it would
/// hide the tag from the list's selection.
struct SidebarRow: View {
    let screen: Screen
    let badge: SidebarBadge?

    var body: some View {
        HStack(spacing: 6) {
            Label(screen.title, systemImage: screen.systemImage)
                .labelStyle(SidebarLabelStyle())
            Spacer(minLength: 4)
            if let badge {
                SidebarBadgeView(badge: badge, isSelected: nil)
            }
        }
        .accessibilityElement(children: .combine)
    }
}

/// A row pinned under the list. It is a button that looks like a list row: selected, it takes
/// the system's own selection colours, which follow the accent colour and turn grey while the
/// window is not the key window.
struct PinnedSidebarRow: View {
    let screen: Screen
    let badge: SidebarBadge?
    let isSelected: Bool
    let select: () -> Void
    @Environment(\.controlActiveState) private var activeState

    /// Whether the row shows the emphasized selection: selected, in the key window.
    private var isEmphasized: Bool { isSelected && activeState == .key }

    var body: some View {
        Button(action: select) {
            HStack(spacing: 6) {
                Label(screen.title, systemImage: screen.systemImage)
                    .labelStyle(SidebarLabelStyle(isSelected: isEmphasized))
                    .foregroundStyle(isEmphasized ? AnyShapeStyle(Color(nsColor: .alternateSelectedControlTextColor)) : AnyShapeStyle(.primary))
                Spacer(minLength: 4)
                if let badge {
                    SidebarBadgeView(badge: badge, isSelected: isEmphasized)
                }
            }
            .padding(.horizontal, 8)
            .frame(height: 28)
            .contentShape(Rectangle())
            .background(selection, in: RoundedRectangle(cornerRadius: 8, style: .continuous))
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isSelected ? [.isSelected] : [])
    }

    private var selection: Color {
        guard isSelected else { return .clear }
        return Color(nsColor: isEmphasized ? .selectedContentBackgroundColor : .unemphasizedSelectedContentBackgroundColor)
    }
}

/// The count after a row: orange when a decision waits, plain grey for steps left. The selected
/// row shows it in white.
struct SidebarBadgeView: View {
    let badge: SidebarBadge
    /// Whether the row is selected; `nil` takes it from the list row the badge sits in.
    let isSelected: Bool?
    @Environment(\.backgroundProminence) private var prominence

    var body: some View {
        let selected = isSelected ?? (prominence == .increased)
        let text = Text(badge.count, format: .number)
            .font(.system(size: 11, weight: .semibold))
            .monospacedDigit()
        Group {
            if selected {
                text.foregroundStyle(.white)
            } else if badge.needsDecision {
                text
                    .foregroundStyle(Theme.warning)
                    .padding(.horizontal, 7)
                    .padding(.vertical, 1)
                    .background(Theme.warning.opacity(0.14), in: Capsule())
            } else {
                text.foregroundStyle(.secondary)
            }
        }
        .accessibilityLabel(badge.spoken)
    }
}

/// The icon and name of a sidebar row: every icon in a column of one width, with room before
/// the name, so the names line up whatever the shape of the icon.
struct SidebarLabelStyle: LabelStyle {
    /// Whether the row is selected; `nil` takes it from the list row the label sits in.
    var isSelected: Bool?

    func makeBody(configuration: Configuration) -> some View {
        HStack(spacing: 9) {
            SidebarIcon(isSelected: isSelected) { configuration.icon }
                .frame(width: 22, alignment: .center)
            configuration.title
        }
    }
}

/// The icon of a sidebar row in the accent color, white on the selected row.
struct SidebarIcon<Icon: View>: View {
    let isSelected: Bool?
    @ViewBuilder var icon: () -> Icon
    @Environment(\.backgroundProminence) private var prominence

    var body: some View {
        let selected = isSelected ?? (prominence == .increased)
        icon().foregroundStyle(selected ? AnyShapeStyle(.white) : AnyShapeStyle(.tint))
    }
}
