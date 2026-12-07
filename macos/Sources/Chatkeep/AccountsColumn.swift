import ChatkeepKit
import SwiftUI

/// The Accounts column of a table: the accounts of a row counted, so the table keeps one column
/// with any number of accounts. Who exactly shows in the strip under the table.
struct AccountTallyCell: View {
    let tally: AccountTally

    var body: some View {
        HStack(spacing: 6) {
            switch tally {
            case .none:
                EmptyView()
            case .all:
                Image(systemName: "checkmark")
                    .fontWeight(.semibold)
                    .foregroundStyle(.green)
            case .missing:
                if let chip = tally.chip { Pill(text: chip, color: Theme.warning) }
            case .unknown:
                if let chip = tally.chip { Pill(text: chip, color: .secondary) }
            case .differs:
                if let chip = tally.chip { Pill(text: chip, color: Theme.warning, systemImage: "exclamationmark.triangle.fill") }
            case .onlyIn:
                EmptyView()
            }
            if !tally.detail.isEmpty {
                Text(tally.detail)
                    .foregroundStyle(.secondary)
                    .lineLimit(1)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .contentShape(Rectangle())
        .help(tally == .none ? "" : tally.spoken)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(tally.spoken)
    }
}

/// Under a table, at the bottom of the table's section: the selected row's name and one chip
/// per account, wrapping onto more lines, so every account shows by name however many there are.
struct AccountStrip: View {
    let title: String
    let entries: [AccountEntry]
    /// What shows when the row is for no account.
    var noAccounts = "It belongs to no account."
    /// The tooltip of one account's chip, when there is more to say.
    var help: (AccountEntry) -> String? = { _ in nil }

    var body: some View {
        TableStrip(title: title) {
            let shown = entries.filter { $0.mark != nil }
            if shown.isEmpty {
                Text(noAccounts).foregroundStyle(.secondary)
            } else {
                WrappingLayout(spacing: 6) {
                    ForEach(Array(shown.enumerated()), id: \.offset) { _, entry in
                        chip(entry)
                            .help(help(entry) ?? spoken(entry))
                            .accessibilityLabel(spoken(entry))
                    }
                }
            }
        }
    }

    @ViewBuilder
    private func chip(_ entry: AccountEntry) -> some View {
        switch entry.mark {
        case .has: Pill(text: entry.name, color: .green, systemImage: "checkmark")
        case .missing: Pill(text: "\(entry.name) · Missing", color: Theme.warning)
        case .differs: Pill(text: "\(entry.name) · Differs", color: Theme.warning, systemImage: "exclamationmark.triangle.fill")
        case .unknown: Pill(text: "\(entry.name) · Unknown", color: .secondary)
        case .other(let raw): Pill(text: "\(entry.name) · \(raw)", color: .secondary)
        case nil: EmptyView()
        }
    }

    private func spoken(_ entry: AccountEntry) -> String {
        switch entry.mark {
        case .has: "\(entry.name) has it"
        case .missing: "\(entry.name) does not have it"
        case .differs: "\(entry.name) has another version"
        case .unknown: "Not known for \(entry.name)"
        case .other(let raw): "\(entry.name): \(raw)"
        case nil: ""
        }
    }
}

/// The bar at the bottom of a table's section, for its selected row: the row's name, then what
/// is said about it.
struct TableStrip<Content: View>: View {
    let title: String
    @ViewBuilder var content: () -> Content

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 14) {
            Text(title)
                .fontWeight(.semibold)
                .lineLimit(1)
                .frame(maxWidth: 220, alignment: .leading)
            content()
            Spacer(minLength: 0)
        }
        .padding(.horizontal, 18)
        .padding(.vertical, 11)
        .frame(maxWidth: .infinity, alignment: .leading)
        .overlay(alignment: .top) { Divider() }
    }
}
