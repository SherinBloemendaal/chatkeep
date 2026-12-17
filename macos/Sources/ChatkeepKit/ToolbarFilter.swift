import Foundation

/// The filter of a screen, chosen from a menu behind one icon in the toolbar: Chats, Scheduled
/// Tasks, Environments and Activity.
public protocol ToolbarFilter: Hashable, Identifiable, CaseIterable where AllCases == [Self] {
    /// The choice in the menu: `All`, `To decide`.
    var title: String { get }
    /// The choice that shows everything.
    static var all: Self { get }
}

extension ToolbarFilter {
    /// The words next to the filter icon: the choice, and nothing while it shows everything.
    public var shownText: String? {
        self == Self.all ? nil : title
    }

    /// The name of the filter for VoiceOver and the tooltip: `Show: To decide`.
    public var spoken: String {
        "Show: \(title)"
    }
}

extension SyncItemFilter: ToolbarFilter {}

extension ActivityFilter: ToolbarFilter {}
