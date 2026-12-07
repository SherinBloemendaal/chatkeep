import ChatkeepKit
import SwiftUI

/// A dialog of the gateway: its title with the explanation behind a question mark, what it asks,
/// and its buttons at the bottom right, on the plain ground of every sheet.
struct GatewayDialog<Content: View, Leading: View, Buttons: View>: View {
    let title: String
    var help: String?
    var width: CGFloat = 460
    @ViewBuilder var content: () -> Content
    /// Buttons at the bottom left, apart from the ones that close the dialog.
    @ViewBuilder var leading: () -> Leading
    @ViewBuilder var buttons: () -> Buttons

    var body: some View {
        VStack(alignment: .leading, spacing: 16) {
            HStack(spacing: 6) {
                Text(title).font(.title2.weight(.semibold))
                if let help { HelpTip(text: help) }
            }
            content()
                .frame(maxWidth: .infinity, alignment: .leading)
            GlassGroup(spacing: 8) {
                HStack(spacing: 8) {
                    leading()
                    Spacer(minLength: 0)
                    buttons()
                }
                .controlSize(.large)
            }
        }
        .padding(20)
        .frame(width: width)
        .groundBackground()
    }
}

extension GatewayDialog where Leading == EmptyView {
    init(
        title: String,
        help: String? = nil,
        width: CGFloat = 460,
        @ViewBuilder content: @escaping () -> Content,
        @ViewBuilder buttons: @escaping () -> Buttons
    ) {
        self.init(title: title, help: help, width: width, content: content, leading: { EmptyView() }, buttons: buttons)
    }
}

/// A field of a dialog: its name above it, a mistake under it.
struct DialogField<Field: View>: View {
    let title: String
    var error: String?
    @ViewBuilder var field: () -> Field

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title).font(.callout.weight(.medium))
            field()
            if let error {
                Label(error, systemImage: "exclamationmark.circle.fill")
                    .foregroundStyle(Theme.failure)
                    .font(.callout)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// A failure inside a dialog: what went wrong, and Try Again.
struct DialogFailure: View {
    let title: String
    let text: String
    let retry: () -> Void

    init(title: String, text: String, retry: @escaping () -> Void) {
        self.title = title
        self.text = text
        self.retry = retry
    }

    init(_ error: ChatkeepError, retry: @escaping () -> Void) {
        self.init(title: error.message, text: error.plainHint ?? "", retry: retry)
    }

    var body: some View {
        NoticeBanner(kind: .error, title: title, text: text) {
            Button("Try Again", action: retry)
                .secondaryActionStyle()
        }
    }
}

/// The Cancel button of a dialog, switched off while its change runs.
struct DialogCancel: View {
    var busy = false
    let action: () -> Void

    var body: some View {
        Button("Cancel", role: .cancel, action: action)
            .secondaryActionStyle()
            .keyboardShortcut(.cancelAction)
            .disabled(busy)
    }
}

// MARK: - Add Connector

/// `claude gateway add`. A connector that needs a sign-in goes straight on to it.
struct AddGatewayConnectorSheet: View {
    @State private var name: String
    @State private var url: String
    @State private var run = GatewayRun<GatewayReport>()
    /// What the last try said, until a field changes.
    @State private var failure: GatewayAddFailure?
    @FocusState private var focus: Field?
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    private enum Field {
        case name
        case address
    }

    init(name: String, url: String) {
        _name = State(initialValue: name)
        _url = State(initialValue: url)
    }

    private var list: GatewayList? { app.connectors.gateway }

    private var nameError: String? {
        if let problem = GatewayForm.nameProblem(name, in: list) { return problem }
        if case .name(let text)? = failure { return text }
        return nil
    }

    private var addressError: String? {
        if let problem = GatewayForm.addressProblem(url, in: list) { return problem }
        if case .address(let text)? = failure { return text }
        return nil
    }

    private var canAdd: Bool {
        !GatewayForm.cleaned(name).isEmpty && !GatewayForm.cleaned(url).isEmpty
            && nameError == nil && addressError == nil && !run.isRunning
    }

    var body: some View {
        GatewayDialog(
            title: "Add Connector",
            help: "A service with an address of its own: the software of your company or a server of your own. Chatkeep signs in to it and hands its tools on through the address"
        ) {
            VStack(alignment: .leading, spacing: 14) {
                DialogField(title: "Name", error: nameError) {
                    TextField("Name", text: $name)
                        .labelsHidden()
                        .pillField()
                        .focused($focus, equals: .name)
                }
                DialogField(title: "Address", error: addressError) {
                    TextField("Address", text: $url, prompt: Text("https://"))
                        .labelsHidden()
                        .pillField()
                        .autocorrectionDisabled()
                        .focused($focus, equals: .address)
                }
                if run.isRunning {
                    InlineProgress(text: "Asking the service whether it needs a sign-in…")
                }
                switch failure {
                case .nothingAnswers?:
                    DialogFailure(title: "Nothing answers at this address", text: "Check the address and the internet connection of this Mac.", retry: add)
                case .other?:
                    if let error = run.error { DialogFailure(error, retry: add) }
                case .name?, .address?, nil:
                    EmptyView()
                }
            }
            .disabled(run.isRunning)
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Add", action: add)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(!canAdd)
                .help(canAdd ? "Add the connector" : "Fill in a name and an address first")
        }
        .interactiveDismissDisabled(run.isRunning)
        .onAppear { focus = name.isEmpty ? .name : .address }
        .onChange(of: name) { failure = nil }
        .onChange(of: url) { failure = nil }
    }

    private func add() {
        guard canAdd || failure == .nothingAnswers || failure == .other else { return }
        let address = GatewayForm.cleaned(url)
        failure = nil
        run.run(CLI.addGatewayConnector(name: GatewayForm.cleaned(name), url: address), with: app.runner) { response in
            guard let connector = response?.data?.connector else {
                if let error = run.error { failure = GatewayAddFailure(error, address: address, list: list) }
                return
            }
            app.dataChanged()
            guard connector.state != .ready, connector.auth != .none else {
                dismiss()
                return
            }
            // Straight on to its sign-in, in place of this dialog.
            app.connectors.signIn(connector, in: app)
        }
    }
}

// MARK: - Sign In

/// `claude gateway sign-in`: the page of the service opens in the browser, and the dialog waits
/// until the tool has the answer. Cancel stops the tool, which leaves the connector as it was.
struct GatewaySignInSheet: View {
    let connector: GatewayConnector
    @State private var run = GatewayRun<GatewayReport>()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        GatewayDialog(
            title: "Sign In to \(connector.name)",
            help: "You sign in on the page of the service, in your browser. Chatkeep never sees your password. What it gets back is kept in the Keychain of this Mac"
        ) {
            if let error = run.error {
                if let words = GatewaySignInOutcome(error).words(name: connector.name) {
                    DialogFailure(title: words.title, text: words.text, retry: start)
                } else {
                    DialogFailure(error, retry: start)
                }
            } else {
                HStack(spacing: 10) {
                    ProgressView().controlSize(.small)
                    Text("The sign-in page of \(connector.name) is open in your browser. Chatkeep waits for it.")
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        } buttons: {
            DialogCancel {
                run.stop()
                dismiss()
            }
            if run.error == nil {
                Button("Open the Page Again", action: start)
                    .secondaryActionStyle()
                    .help("Start the sign-in again, with a new page in your browser")
            }
        }
        .onAppear(perform: start)
        // However the dialog goes, the tool does not keep waiting for the browser.
        .onDisappear { if run.isRunning { run.stop() } }
    }

    private func start() {
        run.stop()
        run.run(CLI.signInGateway(connector.key), with: app.runner) { response in
            if response?.data != nil {
                app.dataChanged()
                dismiss()
            } else if let error = run.error, GatewaySignInOutcome(error) == .needsKey {
                // The service has no sign-in page Chatkeep can use: it takes a key instead.
                app.present(.gatewayKey(connector))
            } else {
                app.dataChanged()
            }
        }
    }
}

// MARK: - Key

/// `claude gateway set-key`. The key goes to the tool on stdin only, and the field is emptied
/// once it is kept.
struct GatewayKeySheet: View {
    let connector: GatewayConnector
    @State private var key = ""
    @State private var run = GatewayRun<GatewayReport>()
    @State private var failure: GatewayKeyFailure?
    @FocusState private var isFocused: Bool
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    private var keyError: String? {
        if case .key(let text)? = failure { return text }
        return nil
    }

    private var canSave: Bool { GatewayKeyFailure.input(key) != nil && !run.isRunning }

    var body: some View {
        GatewayDialog(
            title: "Key of \(connector.name)",
            help: "This service has no sign-in page. Its key is kept in the Keychain of this Mac, not in a file, and Chatkeep never shows it again"
        ) {
            VStack(alignment: .leading, spacing: 14) {
                DialogField(title: "Key", error: keyError) {
                    SecureField("Key", text: $key)
                        .labelsHidden()
                        .pillField()
                        .focused($isFocused)
                }
                if run.isRunning {
                    InlineProgress(text: "Trying the key with \(connector.name)…")
                }
                switch failure {
                case .unreachable?:
                    DialogFailure(title: "\(connector.name) does not answer", text: "Check the internet connection of this Mac and try again.", retry: save)
                case .other?:
                    if let error = run.error { DialogFailure(error, retry: save) }
                case .key?, nil:
                    EmptyView()
                }
            }
            .disabled(run.isRunning)
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Save", action: save)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(!canSave)
                .help(canSave ? "Keep the key in the Keychain" : "Paste the key first")
        }
        .interactiveDismissDisabled(run.isRunning)
        .onAppear { isFocused = true }
        .onChange(of: key) { failure = nil }
        .onDisappear { key = "" }
    }

    private func save() {
        guard let input = GatewayKeyFailure.input(key), !run.isRunning else { return }
        failure = nil
        run.run(CLI.setGatewayKey(connector.key), input: input, with: app.runner) { response in
            guard response != nil else {
                if let error = run.error { failure = GatewayKeyFailure(error, name: connector.name) }
                return
            }
            key = ""
            app.dataChanged()
            dismiss()
        }
    }
}

// MARK: - Sign Out

/// `claude gateway sign-out`: the connector stays, its sign-in or key goes.
struct GatewaySignOutSheet: View {
    let connector: GatewayConnector
    @State private var run = GatewayRun<GatewayReport>()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        GatewayDialog(title: "Sign Out of \(connector.name)?") {
            VStack(alignment: .leading, spacing: 12) {
                Text("Chatkeep forgets this \(connector.auth == .key ? "key" : "sign-in") and takes it out of the Keychain. Apps that use the address lose the tools of \(connector.name). The connector stays in this list.")
                    .fixedSize(horizontal: false, vertical: true)
                if let error = run.error { DialogFailure(error, retry: signOut) }
            }
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Sign Out", role: .destructive, action: signOut)
                .destructiveActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(run.isRunning)
        }
        .interactiveDismissDisabled(run.isRunning)
    }

    private func signOut() {
        run.run(CLI.signOutGateway(connector.key), with: app.runner) { response in
            app.dataChanged()
            if response != nil {
                dismiss()
            }
        }
    }
}

// MARK: - Choose Tools

/// `claude gateway tools --only` (or `--all`): which tools are handed on. With none on, Save
/// switches the connector off instead.
struct GatewayToolsSheet: View {
    let connector: GatewayConnector
    @State private var choice: GatewayToolChoice
    @State private var run = GatewayRun<GatewayReport>()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    init(connector: GatewayConnector) {
        self.connector = connector
        _choice = State(initialValue: GatewayToolChoice(connector))
    }

    private var example: String {
        connector.tools.first?.exposedName ?? "\(connector.prefix)__search"
    }

    var body: some View {
        GatewayDialog(
            title: "Tools of \(connector.name)",
            help: "Only the tools you leave on are handed on at the address. There a tool has the name of its connector in front, such as \(example)",
            width: 540
        ) {
            VStack(alignment: .leading, spacing: 12) {
                ScrollView {
                    VStack(alignment: .leading, spacing: 0) {
                        ForEach(Array(connector.tools.enumerated()), id: \.element.id) { index, tool in
                            if index > 0 { Divider() }
                            Toggle(isOn: Binding(get: { choice.isOn(tool) }, set: { choice.set(tool, on: $0) })) {
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(tool.name).font(.body.monospaced())
                                    if let description = tool.description, !description.isEmpty {
                                        Text(description)
                                            .font(.callout)
                                            .foregroundStyle(.secondary)
                                            .lineLimit(3)
                                            .fixedSize(horizontal: false, vertical: true)
                                    }
                                }
                            }
                            .toggleStyle(.checkbox)
                            .padding(.horizontal, 12)
                            .padding(.vertical, 8)
                            .help(tool.title ?? tool.exposedName)
                        }
                    }
                }
                .frame(maxHeight: 380)
                .sectionCard()
                if choice.noneOn {
                    NoticeBanner(kind: .decide, title: "No tool is on", text: "Save switches \(connector.name) off. Its sign-in stays.")
                }
                if let error = run.error { DialogFailure(error, retry: save) }
            }
            .disabled(run.isRunning)
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button(choice.saveTitle, action: save)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(run.isRunning)
        }
        .interactiveDismissDisabled(run.isRunning)
    }

    private func save() {
        guard let command = choice.command else {
            dismiss()
            return
        }
        run.run(command, with: app.runner) { response in
            app.dataChanged()
            if response != nil { dismiss() }
        }
    }
}

// MARK: - Rename

/// `claude gateway rename`: the key stays, the names of its tools at the address change.
struct RenameGatewayConnectorSheet: View {
    let connector: GatewayConnector
    @State private var name: String
    @State private var run = GatewayRun<GatewayReport>()
    @FocusState private var isFocused: Bool
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    init(connector: GatewayConnector) {
        self.connector = connector
        _name = State(initialValue: connector.name)
    }

    private var nameError: String? {
        if let problem = GatewayForm.nameProblem(name, in: app.connectors.gateway, except: connector.key) { return problem }
        guard let error = run.error else { return nil }
        return switch GatewayRefusal(error) {
        case .nameTaken: "Another connector has this name."
        case .badName: "Use at most \(GatewayForm.longestName) characters, on one line."
        default: nil
        }
    }

    private var canRename: Bool {
        let cleaned = GatewayForm.cleaned(name)
        return !cleaned.isEmpty && cleaned != connector.name && nameError == nil && !run.isRunning
    }

    private var example: String {
        connector.tools.first?.exposedName ?? "\(connector.prefix)__search"
    }

    var body: some View {
        GatewayDialog(
            title: "Rename \(connector.name)",
            help: "The name stands in front of its tools at the address, as in \(example), so a new name gives them new names. A scheduled task that names a tool has to be changed by hand"
        ) {
            VStack(alignment: .leading, spacing: 14) {
                DialogField(title: "Name", error: nameError) {
                    TextField("Name", text: $name)
                        .labelsHidden()
                        .pillField()
                        .focused($isFocused)
                }
                if let error = run.error, nameError == nil { DialogFailure(error, retry: rename) }
            }
            .disabled(run.isRunning)
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Rename", action: rename)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(!canRename)
        }
        .interactiveDismissDisabled(run.isRunning)
        .onAppear { isFocused = true }
        .onChange(of: name) { run.reset() }
    }

    private func rename() {
        guard canRename || run.error != nil else { return }
        run.run(CLI.renameGatewayConnector(connector.key, to: GatewayForm.cleaned(name)), with: app.runner) { response in
            app.dataChanged()
            if response != nil { dismiss() }
        }
    }
}

// MARK: - Remove

/// `claude gateway remove`: the connector and its sign-in go.
struct RemoveGatewayConnectorSheet: View {
    let connector: GatewayConnector
    @State private var run = GatewayRun<GatewayReport>()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        GatewayDialog(title: "Remove \(connector.name)?") {
            VStack(alignment: .leading, spacing: 12) {
                Text(sentence)
                    .fixedSize(horizontal: false, vertical: true)
                if let error = run.error { DialogFailure(error, retry: remove) }
            }
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Remove", role: .destructive, action: remove)
                .destructiveActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(run.isRunning)
        }
        .interactiveDismissDisabled(run.isRunning)
    }

    private var sentence: String {
        let keychain = switch connector.auth {
        case .key: ", and Chatkeep takes its key out of the Keychain"
        case .none: ""
        case .oauth, .unknown: ", and Chatkeep takes its sign-in out of the Keychain"
        }
        return "Apps that use the address lose its tools\(keychain). Nothing changes at \(connector.name) itself."
    }

    private func remove() {
        run.run(CLI.removeGatewayConnector(connector.key), with: app.runner) { response in
            app.dataChanged()
            if response != nil {
                dismiss()
            }
        }
    }
}

// MARK: - The address

/// Why a change to the address failed, as a notice on the page or in a dialog, with the button
/// that leads to the fix: Change Port when another program has the port, New Address when its
/// file cannot be read, else Try Again. The key is never in it.
struct GatewayAddressFailureNotice: View {
    let error: ChatkeepError
    var retry: (() -> Void)?
    var dismiss: (() -> Void)?
    @Environment(AppModel.self) private var app

    var body: some View {
        let failure = GatewayAddressFailure(error)
        let words = GatewayAddressFailure.words(error)
        NoticeBanner(kind: .error, title: words.title, text: words.text) {
            HStack(spacing: 8) {
                if let title = failure.actionTitle {
                    let busy = app.connectors.isTakingOver ? "Chatkeep is starting the address again." : nil
                    Button(title) {
                        if failure == .portTaken {
                            app.connectors.changePort(in: app)
                        } else {
                            app.present(.newGatewayAddress)
                        }
                    }
                    .secondaryActionStyle()
                    .disabled(busy != nil)
                    .help(busy ?? title)
                } else if let retry {
                    Button("Try Again", action: retry)
                        .secondaryActionStyle()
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

/// `claude gateway address on`: keep the address answering in the background.
struct TurnOnGatewayAddressSheet: View {
    @State private var run = GatewayRun<GatewayAddressReport>()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        GatewayDialog(
            title: "Turn On the Address?",
            help: GatewayAddressBar.help
        ) {
            VStack(alignment: .leading, spacing: 12) {
                Text("Chatkeep keeps one address answering on this Mac, also after a restart. Claude Code in a terminal, Cursor and other apps can then use your connectors through it.")
                    .fixedSize(horizontal: false, vertical: true)
                if run.isRunning {
                    InlineProgress(text: "Turning on the address…")
                }
                if let error = run.error {
                    GatewayAddressFailureNotice(error: error, retry: turnOn)
                }
            }
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Turn On", action: turnOn)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(run.isRunning || run.error != nil)
                .help(run.error == nil ? "Keep the address answering on this Mac" : "See the message above")
        }
        .interactiveDismissDisabled(run.isRunning)
    }

    private func turnOn() {
        run.run(CLI.turnOnGatewayAddress(), with: app.runner) { response in
            app.connectors.addressChanged(in: app)
            if response != nil { dismiss() }
        }
    }
}

/// `claude gateway address off`: stop answering in the background; the address is kept.
struct TurnOffGatewayAddressSheet: View {
    @State private var run = GatewayRun<GatewayAddressReport>()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        GatewayDialog(title: "Turn Off the Address?") {
            VStack(alignment: .leading, spacing: 12) {
                Text("Claude Code, Cursor and other apps that use it lose your connectors until you turn it on again. The address stays the same.")
                    .fixedSize(horizontal: false, vertical: true)
                if let error = run.error {
                    GatewayAddressFailureNotice(error: error, retry: turnOff)
                }
            }
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Turn Off", role: .destructive, action: turnOff)
                .destructiveActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(run.isRunning)
        }
        .interactiveDismissDisabled(run.isRunning)
    }

    private func turnOff() {
        run.run(CLI.turnOffGatewayAddress(), with: app.runner) { response in
            app.connectors.addressChanged(in: app)
            if response != nil { dismiss() }
        }
    }
}

/// `claude gateway address new`: a new key; the old address stops working at once.
struct NewGatewayAddressSheet: View {
    @State private var run = GatewayRun<GatewayAddressReport>()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        GatewayDialog(
            title: "Stop the Old Address and Make a New One?",
            help: "Do this when someone else may have the address: with it they could use your connectors"
        ) {
            VStack(alignment: .leading, spacing: 12) {
                Text("The old address stops working at once. Copy the new one afterwards and give it to Claude Code, Cursor and the other apps that use it.")
                    .fixedSize(horizontal: false, vertical: true)
                if let error = run.error {
                    GatewayAddressFailureNotice(error: error, retry: makeNew)
                }
            }
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Make New Address", role: .destructive, action: makeNew)
                .destructiveActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(run.isRunning)
        }
        .interactiveDismissDisabled(run.isRunning)
    }

    private func makeNew() {
        run.run(CLI.newGatewayAddress(), with: app.runner) { response in
            app.connectors.addressChanged(in: app)
            if response != nil { dismiss() }
        }
    }
}

/// `claude gateway address port`: the same key on another port.
struct GatewayAddressPortSheet: View {
    let current: Int
    @State private var text: String
    @State private var run = GatewayRun<GatewayAddressReport>()
    @FocusState private var isFocused: Bool
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    init(current: Int) {
        self.current = current
        _text = State(initialValue: String(current))
    }

    private var port: Int? { GatewayPortForm.port(text) }

    private var portError: String? {
        if let problem = GatewayPortForm.problem(text) { return problem }
        guard let error = run.error, GatewayAddressFailure(error) == .portTaken, let port else { return nil }
        return GatewayPortForm.takenProblem(port)
    }

    /// Why Change Port cannot run; `nil` when it can.
    private var changeProblem: String? {
        if run.isRunning { return "Chatkeep is changing the port." }
        guard let port, portError == nil else { return "Fill in a port from \(GatewayPortForm.lowest) to \(GatewayPortForm.highest) first." }
        return port == current ? "This is the port the address has now." : nil
    }

    var body: some View {
        GatewayDialog(
            title: "Change the Port",
            help: "The port is the number after 127.0.0.1: in the address. Pick another one when another program uses it. Apps that use the address need the new one afterwards"
        ) {
            VStack(alignment: .leading, spacing: 14) {
                DialogField(title: "Port", error: portError) {
                    TextField("Port", text: $text, prompt: Text(String(GatewayPortForm.usual)))
                        .labelsHidden()
                        .pillField()
                        .frame(width: 140)
                        .focused($isFocused)
                }
                if let error = run.error, GatewayAddressFailure(error) != .portTaken {
                    GatewayAddressFailureNotice(error: error, retry: change)
                }
            }
            .disabled(run.isRunning)
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Change Port", action: change)
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(changeProblem != nil)
                .help(changeProblem ?? "Answer on port \(text) from now on")
        }
        .interactiveDismissDisabled(run.isRunning)
        .onAppear { isFocused = true }
        .onChange(of: text) { run.reset() }
    }

    private func change() {
        guard let port, changeProblem == nil || run.error != nil else { return }
        run.run(CLI.gatewayAddressPort(port), with: app.runner) { response in
            app.connectors.addressChanged(in: app)
            if response != nil { dismiss() }
        }
    }
}

// MARK: - Traffic

/// `claude gateway log`: every request that reached the address, newest first. Failed Only asks
/// the tool with `--failed`; the tool's `total` is the whole log either way.
struct GatewayTrafficSheet: View {
    @State private var filter = GatewayTrafficFilter.all
    @State private var log = Loadable<GatewayTrafficLog>()
    /// The filter `log` was read with.
    @State private var shownFilter: GatewayTrafficFilter?
    @State private var isConfirmingClear = false
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    /// How many requests the whole log holds; `nil` while that is not read.
    private var wholeTotal: Int? {
        log.value?.total
    }

    /// The log read with the filter that is chosen now.
    private var current: GatewayTrafficLog? {
        shownFilter == filter ? log.value : nil
    }

    var body: some View {
        let clear = GatewayTraffic.clearProblem(wholeTotal: wholeTotal)
        let refresh = GatewayTraffic.refreshProblem(isLoading: log.isLoading)
        GatewayDialog(title: GatewayTraffic.title, help: GatewayTraffic.help, width: 820) {
            VStack(alignment: .leading, spacing: 12) {
                HStack(spacing: 8) {
                    filterMenu
                    Spacer(minLength: 8)
                    if let current, let count = GatewayTraffic.count(current, filter: filter) {
                        Text(count).foregroundStyle(.secondary)
                    }
                }
                if let error = log.error {
                    ErrorNotice(error: error, retry: load, dismiss: { log.error = nil })
                }
                content
                    .frame(height: 420)
            }
        } leading: {
            Button("Clear Log…") { isConfirmingClear = true }
                .secondaryActionStyle()
                .disabled(clear != nil)
                .help(clear ?? "Remove every request from the log")
        } buttons: {
            Button("Refresh", action: load)
                .secondaryActionStyle()
                .disabled(refresh != nil)
                .help(refresh ?? "Read the log again")
            Button("Done") { dismiss() }
                .primaryActionStyle()
                .keyboardShortcut(.defaultAction)
        }
        .task { load() }
        .onChange(of: filter) { load() }
        .onDisappear { log.stop() }
        .sheet(isPresented: $isConfirmingClear) {
            ClearGatewayTrafficSheet(total: wholeTotal ?? 0, cleared: load)
                .environment(app)
        }
    }

    private var filterMenu: some View {
        Menu(filter.title) {
            Picker("Show", selection: $filter) {
                ForEach(GatewayTrafficFilter.allCases) { option in
                    Text(option.title).tag(option)
                }
            }
            .pickerStyle(.inline)
            .labelsHidden()
        }
        .pillMenuStyle()
        .fixedSize()
        .help("Show every request, or only the ones that did not work")
    }

    @ViewBuilder
    private var content: some View {
        if let current {
            if current.entries.isEmpty {
                let empty = GatewayTraffic.empty(filter, wholeTotal: wholeTotal)
                ContentUnavailableView {
                    Label(empty.title, systemImage: "arrow.left.arrow.right")
                } description: {
                    Text(empty.text)
                }
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .sectionCard()
            } else {
                table(current.entries)
            }
        } else if log.error == nil {
            LoadingView(text: "Reading the traffic log…")
        } else {
            Color.clear
        }
    }

    /// One row of the table: the log has no ids, and the same request can stand twice.
    private struct Row: Identifiable {
        let id: Int
        let entry: GatewayTrafficLog.Entry
    }

    private func table(_ entries: [GatewayTrafficLog.Entry]) -> some View {
        let rows = entries.enumerated().map { Row(id: $0.offset, entry: $0.element) }
        let now = Date()
        return Table(rows) {
            TableColumn("Time") { row in
                Text(GatewayTraffic.time(row.entry.at, now: now, calendar: .current))
                    .monospacedDigit()
                    .lineLimit(1)
            }
            .width(min: 70, ideal: 130)
            TableColumn("App") { row in
                TrafficCell(cell: GatewayTraffic.app(row.entry))
            }
            .width(min: 90, ideal: 140)
            TableColumn("Connector") { row in
                TrafficCell(cell: GatewayTraffic.connector(row.entry))
            }
            .width(min: 80, ideal: 120)
            TableColumn("Tool") { row in
                TrafficCell(cell: GatewayTraffic.tool(row.entry), monospaced: true)
            }
            .width(min: 90, ideal: 170)
            TableColumn("Result") { row in
                GatewayChipView(chip: GatewayTraffic.result(row.entry))
            }
            .width(min: 80, ideal: 90)
            TableColumn("Took") { row in
                Text(GatewayTraffic.duration(row.entry.durationMs))
                    .monospacedDigit()
                    .lineLimit(1)
                    .frame(maxWidth: .infinity, alignment: .trailing)
            }
            .width(min: 60, ideal: 70)
        }
        .sectionTableStyle()
        .sectionCard()
        .clipShape(RoundedRectangle(cornerRadius: Theme.sectionRadius, style: .continuous))
    }

    private func load() {
        let requested = filter
        log.load(CLI.gatewayLog(last: GatewayTraffic.last, failedOnly: requested.failedOnly), with: app.runner, { $0.data }) { _ in
            shownFilter = requested
        }
    }
}

/// A cell of the traffic table: plain text, grey when it stands in for something the log does
/// not name.
private struct TrafficCell: View {
    let cell: GatewayTrafficCell
    var monospaced = false

    var body: some View {
        Text(cell.text)
            .font(monospaced && !cell.placeholder ? .body.monospaced() : .body)
            .foregroundStyle(cell.placeholder ? .secondary : .primary)
            .lineLimit(1)
            .truncationMode(.middle)
            .help(cell.text)
    }
}

/// `claude gateway log clear`: every request goes, without a copy.
struct ClearGatewayTrafficSheet: View {
    let total: Int
    let cleared: () -> Void
    @State private var run = GatewayRun<Report>()
    @Environment(AppModel.self) private var app
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        GatewayDialog(title: GatewayTraffic.clearTitle) {
            VStack(alignment: .leading, spacing: 12) {
                Text(GatewayTraffic.clearText(total: total))
                    .fixedSize(horizontal: false, vertical: true)
                if let error = run.error { DialogFailure(error, retry: clear) }
            }
        } buttons: {
            DialogCancel(busy: run.isRunning) { dismiss() }
            Button("Clear Log", role: .destructive, action: clear)
                .destructiveActionStyle()
                .keyboardShortcut(.defaultAction)
                .disabled(run.isRunning)
        }
        .interactiveDismissDisabled(run.isRunning)
    }

    private func clear() {
        run.run(CLI.clearGatewayLog(), with: app.runner) { response in
            cleared()
            if response != nil { dismiss() }
        }
    }
}
