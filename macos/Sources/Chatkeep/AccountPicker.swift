import ChatkeepKit
import SwiftUI

/// The accounts of a dialog that picks several: a search over name and e-mail address,
/// Select All for what the search shows, and a list that scrolls inside a fixed height, so a
/// dialog stays the same size with two accounts or with dozens. The count of what is picked
/// goes next to the dialog's buttons, in the `footer` of its `WriteSheet`.
struct AccountPicker: View {
    let choices: [Account]
    @Binding var picked: Set<String>
    /// What to pick and what it does, behind the question mark after the title.
    let help: String
    /// Why there is nothing to pick, when `choices` is empty.
    let emptyText: String
    /// The name of an account as every screen shows it.
    let label: (Account) -> String
    @State private var search = ""

    private static let listHeight: CGFloat = 216

    private var shown: [Account] { AccountPicking.filter(choices, search: search, label: label) }

    var body: some View {
        Section {
            searchField
            list
        } header: {
            HStack(spacing: 4) {
                Text("Accounts")
                HelpTip(text: help)
                Spacer()
                let problem = AccountPicking.selectAllProblem(shown, picked: picked, search: search)
                Button("Select All") { picked = AccountPicking.selectingAll(shown, in: picked) }
                    .buttonStyle(.borderless)
                    .disabled(problem != nil)
                    .help(problem ?? (search.trimmedOrNil == nil ? "Select every account" : "Select every account the search shows"))
            }
        }
    }

    private var searchField: some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass")
                .foregroundStyle(.secondary)
                .accessibilityHidden(true)
            TextField("Search accounts", text: $search, prompt: Text("Search accounts"))
                .textFieldStyle(.plain)
                .labelsHidden()
            if !search.isEmpty {
                Button("Clear the Search", systemImage: "xmark.circle.fill") { search = "" }
                    .labelStyle(.iconOnly)
                    .buttonStyle(.borderless)
                    .foregroundStyle(.secondary)
                    .help("Show every account again")
            }
        }
        .padding(.horizontal, 12)
        .frame(height: 30)
        .pillSurface()
        .disabled(choices.isEmpty)
        .help(choices.isEmpty ? emptyText : "Search by name or e-mail address")
    }

    private var list: some View {
        ScrollView {
            LazyVStack(alignment: .leading, spacing: 0) {
                if choices.isEmpty {
                    Text(emptyText)
                        .foregroundStyle(.secondary)
                        .padding(.vertical, 8)
                } else if shown.isEmpty {
                    Text("No account matches \u{201C}\(search.trimmingCharacters(in: .whitespaces))\u{201D}.")
                        .foregroundStyle(.secondary)
                        .padding(.vertical, 8)
                }
                ForEach(shown) { account in
                    Toggle(isOn: binding(for: account)) {
                        VStack(alignment: .leading, spacing: 1) {
                            Text(label(account))
                            if let detail = AccountPicking.detail(account, among: choices) {
                                Text(detail)
                                    .font(.caption)
                                    .foregroundStyle(.secondary)
                            }
                        }
                    }
                    .toggleStyle(.checkbox)
                    .padding(.vertical, 6)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .help("Account ID: \(account.member)")
                }
            }
            .padding(.horizontal, 2)
        }
        .frame(height: Self.listHeight)
    }

    private func binding(for account: Account) -> Binding<Bool> {
        Binding(
            get: { picked.contains(account.member) },
            set: { if $0 { picked.insert(account.member) } else { picked.remove(account.member) } }
        )
    }
}
