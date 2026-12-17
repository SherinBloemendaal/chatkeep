@testable import ChatkeepKit
import Foundation
import Testing

private let work = "work-id/personal-org"
private let acme = "work-id/acme-org"
private let personal = "home-id/personal-org"

/// The app runs with Acme team open.
private let acmeOpen = AccountList.App(running: true, open: acme, openKnown: true)
/// The app runs and its log does not say what it has open.
private let unknown = AccountList.App(running: true, open: nil, openKnown: false)
/// The app is quit: nothing is open, and that is known.
private let quit = AccountList.App(running: false, open: nil, openKnown: true)

private func todoAccount(_ member: String, signedIn: Bool) -> TodoList.Account {
    let parts = member.split(separator: "/").map(String.init)
    return TodoList.Account(account: parts[0], organization: parts[1], member: member, label: member, signedIn: signedIn, items: [])
}

@Suite("Claude App column")
struct ClaudeAppColumnTests {
    @Test("The organization the app has open is a chip that says Open now")
    func openNow() {
        let presence = ClaudeAppPresence.of(member: acme, signedIn: true, app: acmeOpen)
        #expect(presence == .openNow)
        #expect(presence.text == "Open now")
        #expect(presence.isHighlighted)
    }

    @Test("Another organization of the signed in account is signed in, not open")
    func signedInNotOpen() {
        let presence = ClaudeAppPresence.of(member: work, signedIn: true, app: acmeOpen)
        #expect(presence.text == "Signed in, not open")
        #expect(!presence.isHighlighted)
    }

    @Test("While the app is quit the signed in account says App is quit")
    func appQuit() {
        #expect(ClaudeAppPresence.of(member: work, signedIn: true, app: quit).text == "App is quit")
        #expect(ClaudeAppPresence.of(member: acme, signedIn: true, app: quit).text == "App is quit")
    }

    @Test("An account the app is not signed in with is Signed out, whatever the app does")
    func signedOut() {
        for app in [acmeOpen, unknown, quit, nil] as [AccountList.App?] {
            let presence = ClaudeAppPresence.of(member: personal, signedIn: false, app: app)
            #expect(presence.text == "Signed out")
            #expect(!presence.isHighlighted)
        }
    }

    @Test("When what the app has open is not known, the signed in account says Signed in")
    func openNotKnown() {
        #expect(ClaudeAppPresence.of(member: work, signedIn: true, app: unknown).text == "Signed in")
        #expect(ClaudeAppPresence.of(member: acme, signedIn: true, app: unknown).text == "Signed in")
    }

    @Test("An older tool writes nothing about the app: the signed in account says Signed in")
    func missingData() {
        #expect(ClaudeAppPresence.of(member: work, signedIn: true, app: nil).text == "Signed in")
        #expect(ClaudeAppPresence.of(member: personal, signedIn: false, app: nil).text == "Signed out")
    }

    @Test("An open account that a stale list marks as signed out is still Open now")
    func openWinsOverAStaleSignIn() throws {
        let list = try #require(try Fixture.decode("claude-accounts-ls-app", as: AccountList.self).data)
        let account = try #require(list.accounts.first)
        #expect(!account.signedIn)
        #expect(ClaudeAppPresence.of(account, app: list.app) == .openNow)
    }

    @Test("Every state has a tooltip")
    func tooltips() {
        let states: [ClaudeAppPresence] = [.openNow, .signedInNotOpen, .appQuit, .signedOut, .signedIn]
        #expect(Set(states.map(\.help)).count == states.count)
    }
}

@Suite("To do in Claude and the open account")
struct TodoOpenAccountTests {
    @Test("The open account's card says Open in the Claude app now, the others say to switch")
    func chipPerAccount() {
        #expect(TodoAccountState.of(member: acme, signedIn: true, app: acmeOpen).text == "Open in the Claude app now")
        #expect(TodoAccountState.of(member: work, signedIn: true, app: acmeOpen).text == "Switch to this account first")
        #expect(TodoAccountState.of(member: personal, signedIn: false, app: acmeOpen).text == "Switch to this account first")
        #expect(TodoAccountState.of(member: acme, signedIn: true, app: acmeOpen).opensThisAccount)
        #expect(!TodoAccountState.of(member: work, signedIn: true, app: acmeOpen).opensThisAccount)
    }

    @Test("While the app is quit every card says to switch first")
    func quitChips() {
        #expect(TodoAccountState.of(member: acme, signedIn: true, app: quit) == .switchFirst)
        #expect(TodoAccountState.of(member: personal, signedIn: false, app: quit) == .switchFirst)
        #expect(TodoAccountState.switchFirst.help(label: "Acme team", app: quit).hasPrefix("The Claude app is quit."))
    }

    @Test("When what is open is not known, or the tool is older, a signed in account keeps Signed in")
    func todaysWording() {
        for app in [unknown, nil] as [AccountList.App?] {
            #expect(TodoAccountState.of(member: work, signedIn: true, app: app).text == "Signed in")
            #expect(TodoAccountState.of(member: personal, signedIn: false, app: app).text == "Switch to this account first")
        }
    }

    @Test("The quit banner shows only when the app is known to be quit")
    func quitBanner() {
        #expect(TodoBanner.showsQuit(app: quit))
        #expect(TodoBanner.text(app: quit)
            == "The Claude app is quit. Open in Claude starts it; switch to the account named on the card before you click Connect.")
        for app in [acmeOpen, unknown, nil] as [AccountList.App?] {
            #expect(!TodoBanner.showsQuit(app: app))
            #expect(TodoBanner.text(app: app) == TodoBanner.usual)
        }
    }

    @Test("Only a running app with a known open account names one")
    func openAccount() {
        #expect(ClaudeAppOpen.account(acmeOpen) == acme)
        #expect(ClaudeAppOpen.account(unknown) == nil)
        #expect(ClaudeAppOpen.account(quit) == nil)
        #expect(ClaudeAppOpen.account(nil) == nil)
        // Open, yet not to be believed: no account is named.
        #expect(ClaudeAppOpen.account(AccountList.App(running: true, open: acme, openKnown: false)) == nil)
    }

    @Test("With many accounts the open account's card starts unfolded")
    func openCardUnfolds() {
        let cards = [work, acme, personal, "studio-id/studio-org"].map { todoAccount($0, signedIn: $0.hasPrefix("work-id")) }
        #expect(TodoFolding.initiallyUnfolded(cards, openAccount: ClaudeAppOpen.account(acmeOpen)) == [acme])
        // Not known or quit: the first card, as before.
        #expect(TodoFolding.initiallyUnfolded(cards, openAccount: ClaudeAppOpen.account(unknown)) == [work])
        #expect(TodoFolding.initiallyUnfolded(cards, openAccount: ClaudeAppOpen.account(quit)) == [work])
    }
}
