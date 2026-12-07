import ChatkeepKit
import SwiftUI

/// What a notice is about, which sets its symbol and color.
enum NoticeKind {
    /// Something waits for the user's decision.
    case decide
    /// Something waits, and nobody has to act now.
    case wait
    /// All is well.
    case ok
    /// Something could not be read or done.
    case error

    var symbol: String {
        switch self {
        case .decide: "exclamationmark.triangle.fill"
        case .wait: "pause.circle"
        case .ok: "checkmark.circle.fill"
        case .error: "exclamationmark.octagon.fill"
        }
    }

    var color: Color {
        switch self {
        case .decide: Theme.warning
        case .wait: .secondary
        case .ok: .green
        case .error: Theme.failure
        }
    }
}

/// A notice at the top of a screen: what is going on, why, and the one action that helps, if
/// there is one.
struct NoticeBanner<Action: View>: View {
    typealias Kind = NoticeKind

    let kind: Kind
    let title: String
    let text: String
    @ViewBuilder var action: () -> Action

    var body: some View {
        // A slim section, its icon in the color of its kind: the title and its sentence on one
        // line where they fit, two at most, so a notice never pushes the list far down.
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: kind.symbol)
                .foregroundStyle(kind.color)
                .accessibilityHidden(true)
            (Text(title).fontWeight(.semibold) + Text(text.isEmpty ? "" : "  \(text)").foregroundStyle(.secondary))
                .lineLimit(2)
                .help(text.isEmpty ? title : "\(title)\n\(text)")
            Spacer(minLength: 8)
            action()
                .controlSize(.small)
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
        .frame(maxWidth: .infinity, alignment: .leading)
        .sectionCard()
    }
}

/// The content of a notice without its section, for a notice inside a dialog's form, where the
/// form's own group is the section. An empty `text` leaves the second line out.
struct NoticeRow<Action: View>: View {
    let kind: NoticeKind
    let title: String
    let text: String
    @ViewBuilder var action: () -> Action

    var body: some View {
        HStack(spacing: 12) {
            Image(systemName: kind.symbol)
                .foregroundStyle(kind.color)
                .font(.title3)
                .accessibilityHidden(true)
            VStack(alignment: .leading, spacing: 2) {
                Text(title)
                    .fontWeight(.semibold)
                if !text.isEmpty {
                    Text(text)
                        .foregroundStyle(.secondary)
                        .textSelection(.enabled)
                }
            }
            Spacer(minLength: 0)
            action()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

extension NoticeRow where Action == EmptyView {
    init(kind: NoticeKind, title: String, text: String) {
        self.init(kind: kind, title: title, text: text) { EmptyView() }
    }
}

extension NoticeBanner where Action == EmptyView {
    init(kind: Kind, title: String, text: String) {
        self.init(kind: kind, title: title, text: text) { EmptyView() }
    }
}

/// An error of a read or an action as a notice at the top of a screen: the tool's message, what
/// to do about it, Try Again when reading again helps, and a button to hide it.
/// A hint that holds a command line is left out.
struct ErrorNotice: View {
    let error: ChatkeepError
    /// The name of the retry button: Try Again when it repeats what failed, Refresh when it
    /// only reads the lists again.
    var retryTitle = "Try Again"
    var retry: (() -> Void)?
    var dismiss: (() -> Void)?

    var body: some View {
        NoticeBanner(kind: .error, title: error.message, text: error.plainHint ?? "") {
            HStack(spacing: 8) {
                if let retry {
                    Button(retryTitle, action: retry)
                        .secondaryActionStyle()
                        .help("Read it again")
                }
                if let dismiss {
                    Button("Dismiss", systemImage: "xmark", action: dismiss)
                        .labelStyle(.iconOnly)
                        .buttonStyle(.borderless)
                        .help("Hide this message")
                }
            }
        }
    }
}

/// The banners of a screen, stacked above its content.
struct BannerStack<Content: View>: View {
    @ViewBuilder var content: () -> Content

    var body: some View {
        VStack(spacing: 6) {
            content()
        }
        // The margins of the table section under it, so their edges line up.
        .padding(.horizontal, 16)
        .padding(.top, 6)
        .padding(.bottom, 8)
    }
}

/// The explanation of a screen behind a question mark in the toolbar, next to the window's own
/// title, so no line of help stands under it. The title itself stays the window's: taking it out
/// of the toolbar made the toolbar collapse and pushed the tools of the screen to the wrong end.
struct PageHelp: ToolbarContent {
    let title: String
    let help: String

    var body: some ToolbarContent {
        if #available(macOS 26, *) {
            ToolbarItem(placement: .navigation) { tip }
                .sharedBackgroundVisibility(.hidden)
        } else {
            ToolbarItem(placement: .navigation) { tip }
        }
    }

    private var tip: some View {
        HelpTip(text: help)
            .accessibilityLabel("About \(title)")
    }
}

extension View {
    /// Adds the question mark that explains the screen to its toolbar.
    func pageTitle(_ title: String, help: String) -> some View {
        toolbar { PageHelp(title: title, help: help) }
    }
}

/// An empty state inside a card, for a part of a screen that has nothing yet.
struct EmptyCard<Actions: View>: View {
    let title: String
    let systemImage: String
    let text: String
    @ViewBuilder var actions: () -> Actions

    var body: some View {
        ContentUnavailableView {
            Label(title, systemImage: systemImage)
        } description: {
            Text(text)
        } actions: {
            actions()
        }
        .frame(maxWidth: .infinity)
        .padding(.vertical, 12)
        .sectionCard()
    }
}
