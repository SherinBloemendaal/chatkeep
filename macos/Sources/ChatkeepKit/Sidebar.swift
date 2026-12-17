import Foundation

/// The screens in the sidebar, in the order they show there. A new screen is one case here, in
/// its place in that order, with its group, title and symbol: the sidebar, the View menu and its
/// shortcuts all follow this list.
public enum Screen: String, Hashable, CaseIterable, Identifiable, Sendable {
    case projects
    case queue
    case history
    case stats
    case accounts
    case chats
    case tasks
    case environments
    case connectors
    case plugins
    case todo
    case activity
    case maintenance

    /// The parts of the sidebar.
    public enum Group: Sendable, Hashable, CaseIterable {
        /// Projects and what works on them, at the top.
        case chats
        /// Under the heading "Claude Desktop App".
        case claudeDesktopApp
        /// Pinned at the bottom.
        case pinned

        /// The heading above the group; `nil` for a group without one.
        public var heading: String? {
            switch self {
            case .chats, .pinned: nil
            case .claudeDesktopApp: "Claude Desktop App"
            }
        }
    }

    public var id: Self { self }

    public var group: Group {
        switch self {
        case .projects, .queue, .history, .stats: .chats
        case .accounts, .chats, .tasks, .environments, .connectors, .plugins, .todo: .claudeDesktopApp
        case .activity, .maintenance: .pinned
        }
    }

    public var title: String {
        switch self {
        case .projects: "Projects"
        case .queue: "Queue"
        case .history: "History"
        case .stats: "Stats"
        case .accounts: "Accounts"
        case .chats: "Chats"
        case .tasks: "Scheduled tasks"
        case .environments: "Environments"
        case .connectors: "Connectors"
        case .plugins: "Plugins"
        case .todo: "To do in Claude"
        case .activity: "Activity"
        case .maintenance: "Maintenance"
        }
    }

    public var systemImage: String {
        switch self {
        case .projects: "folder"
        case .queue: "tray.full"
        case .history: "clock.arrow.circlepath"
        case .stats: "chart.bar"
        case .accounts: "person.2"
        case .chats: "bubble.left"
        case .tasks: "calendar.badge.clock"
        case .environments: "square.3.layers.3d"
        case .connectors: "powerplug"
        case .plugins: "puzzlepiece.extension"
        case .todo: "checklist"
        case .activity: "waveform.path.ecg"
        case .maintenance: "wrench.and.screwdriver"
        }
    }

    /// The screens of one group, in sidebar order.
    public static func screens(in group: Group) -> [Screen] {
        allCases.filter { $0.group == group }
    }

    /// Every screen in sidebar order, top to bottom, the pinned ones last.
    public static var sidebarOrder: [Screen] {
        Group.allCases.flatMap { screens(in: $0) }
    }

    /// The shortcut that opens the screen: Command-1 to Command-9 for the first nine in sidebar
    /// order, Command-0 for the tenth, then Option-Command-1 upward for the rest. The app's menus
    /// use none of these for anything else.
    public var shortcut: ScreenShortcut? {
        Self.sidebarOrder.firstIndex(of: self).flatMap(Self.shortcut(at:))
    }

    /// The shortcut of the screen at `index` in sidebar order; `nil` past Option-Command-9,
    /// where the scheme ends.
    public static func shortcut(at index: Int) -> ScreenShortcut? {
        switch index {
        case 0..<9: ScreenShortcut(key: Character(String(index + 1)))
        case 9: ScreenShortcut(key: "0")
        case 10..<19: ScreenShortcut(key: Character(String(index - 9)), option: true)
        default: nil
        }
    }

    /// What Up (`below: false`) or Down does in the sidebar on this screen.
    public enum ArrowKey: Sendable, Hashable {
        /// The list moves its own selection.
        case list
        /// The sidebar moves to this screen: across the edge to the pinned rows, or between them.
        case move(Screen)
        /// Nothing: Down on the last row.
        case stay
    }

    /// With a modifier key held (`withModifier`) the sidebar leaves the key to the list.
    public static func arrowKey(from screen: Screen, below: Bool, withModifier: Bool = false) -> ArrowKey {
        guard !withModifier else { return .list }
        guard let next = screen.neighbor(below: below) else {
            return screen.group == .pinned ? .stay : .list
        }
        return screen.group == .pinned || next.group == .pinned ? .move(next) : .list
    }

    /// The screen above (`below: false`) or below this one in the sidebar, for the arrow keys:
    /// the pinned screens follow the list. `nil` at either end.
    public func neighbor(below: Bool) -> Screen? {
        let order = Self.sidebarOrder
        guard let index = order.firstIndex(of: self) else { return nil }
        let next = below ? index + 1 : index - 1
        return order.indices.contains(next) ? order[next] : nil
    }
}

/// A key that opens a screen, with Command, and Option as well when `option` is set.
public struct ScreenShortcut: Sendable, Hashable {
    public var key: Character
    public var option: Bool

    public init(key: Character, option: Bool = false) {
        self.key = key
        self.option = option
    }

}

/// The count after a sidebar row.
public enum SidebarBadge: Sendable, Hashable {
    /// Something waits for the user's decision: an orange count.
    case decisions(Int)
    /// Steps that are left for the user: a plain grey count.
    case steps(Int)

    public var count: Int {
        switch self {
        case .decisions(let count), .steps(let count): count
        }
    }

    public var needsDecision: Bool {
        if case .decisions = self { true } else { false }
    }

    /// For VoiceOver: `2 decisions waiting`, `1 step left`.
    public var spoken: String {
        switch self {
        case .decisions(let count): count == 1 ? "1 decision waiting" : "\(count) decisions waiting"
        case .steps(let count): count == 1 ? "1 step left" : "\(count) steps left"
        }
    }
}

/// What the badges of the sidebar count. A screen without a count, or with zero, has no badge.
public struct SidebarCounts: Sendable, Hashable {
    /// Queue entries that still have to run.
    public var queue: Int
    /// Chats that wait for the user's decision, over every sync profile.
    public var chatDecisions: Int
    /// Scheduled tasks that wait for the user's decision.
    public var taskDecisions: Int
    /// Environments that wait for the user's decision.
    public var environmentDecisions: Int
    /// Steps the user still has to take in Claude.
    public var todoSteps: Int

    public init(queue: Int = 0, chatDecisions: Int = 0, taskDecisions: Int = 0, environmentDecisions: Int = 0, todoSteps: Int = 0) {
        self.queue = queue
        self.chatDecisions = chatDecisions
        self.taskDecisions = taskDecisions
        self.environmentDecisions = environmentDecisions
        self.todoSteps = todoSteps
    }

    /// The counts of `claude sync items`: the items with status `to_decide` per part.
    public init(queue: Int = 0, items: SyncItems?, todoSteps: Int = 0) {
        self.init(
            queue: queue,
            chatDecisions: items?.decisions(.chats) ?? 0,
            taskDecisions: items?.decisions(.tasks) ?? 0,
            environmentDecisions: items?.decisions(.environments) ?? 0,
            todoSteps: todoSteps
        )
    }

    public func badge(for screen: Screen) -> SidebarBadge? {
        switch screen {
        case .queue: queue > 0 ? .steps(queue) : nil
        case .chats: chatDecisions > 0 ? .decisions(chatDecisions) : nil
        case .tasks: taskDecisions > 0 ? .decisions(taskDecisions) : nil
        case .environments: environmentDecisions > 0 ? .decisions(environmentDecisions) : nil
        case .todo: todoSteps > 0 ? .steps(todoSteps) : nil
        case .projects, .history, .stats, .accounts, .connectors, .plugins, .activity, .maintenance: nil
        }
    }
}
