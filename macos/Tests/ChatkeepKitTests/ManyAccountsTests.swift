@testable import ChatkeepKit
import Foundation
import Testing

private func account(_ label: String, email: String?, organization: String, name: String? = nil) -> Account {
    Account(
        account: "id-\(label)",
        label: label,
        name: name,
        email: email,
        organization: organization,
        member: "id-\(label)/\(organization)",
        chats: 3,
        onDisk: 2,
        signedIn: false,
        dir: "/tmp/\(label)"
    )
}

private let work = account("Work", email: "me@work.test", organization: "personal-org", name: "Work")
private let acme = account("Acme team", email: "me@work.test", organization: "acme-org", name: "Acme team")
private let personal = account("Personal", email: "me@home.test", organization: "personal-org")
private let studio = account("Studio", email: "hello@studio.test", organization: "studio-org")
private let clientA = account("Client Ä", email: nil, organization: "client-a-org")
private let everyone = [work, acme, personal, studio, clientA]

@Suite("Account picker")
struct AccountPickerTests {
    @Test("An empty search shows every account")
    func emptySearch() {
        #expect(AccountPicking.filter(everyone, search: "  ") == everyone)
    }

    @Test("The search looks at what the rows show: the name and the e-mail address, not ids")
    func searchFields() {
        #expect(AccountPicking.filter(everyone, search: "acme") == [acme])
        #expect(AccountPicking.filter(everyone, search: "WORK.TEST") == [work, acme])
        #expect(AccountPicking.filter(everyone, search: "studio-org").isEmpty)
        #expect(AccountPicking.filter(everyone, search: "id-Work").isEmpty)
        // The label the row shows, with the organization in words.
        let shown: (Account) -> String = { $0 == acme ? "Acme team (organization 2)" : $0.label }
        #expect(AccountPicking.filter(everyone, search: "organization 2", label: shown) == [acme])
    }

    @Test("Every word has to match, ignoring case and accents")
    func everyWord() {
        #expect(AccountPicking.filter(everyone, search: "home personal") == [personal])
        #expect(AccountPicking.filter(everyone, search: "client a") == [clientA])
        #expect(AccountPicking.filter(everyone, search: "nobody").isEmpty)
    }

    @Test("Select All adds what the search shows and keeps what it hides")
    func selectAllOnFiltered() {
        let shown = AccountPicking.filter(everyone, search: "work.test")
        let picked = AccountPicking.selectingAll(shown, in: [studio.member])
        #expect(picked == [studio.member, work.member, acme.member])
        #expect(AccountPicking.summary(picked: picked, among: everyone) == "3 of 5 selected")
    }

    @Test("Select All says why it cannot run")
    func selectAllProblem() {
        let shown = AccountPicking.filter(everyone, search: "acme")
        #expect(AccountPicking.selectAllProblem(shown, picked: [], search: "acme") == nil)
        #expect(AccountPicking.selectAllProblem(shown, picked: [acme.member], search: "acme") == "Every account in the list is already selected.")
        #expect(AccountPicking.selectAllProblem([], picked: [], search: "nobody") == "No account matches the search.")
        #expect(AccountPicking.selectAllProblem([], picked: [], search: "") == "There is no account to select.")
    }

    /// The picker shows no ids: the e-mail address under a name the user gave, nothing under an
    /// address that is the name already, and a word when two unnamed accounts share an address.
    @Test("The line under an account tells accounts of one address apart by their name")
    func detailLine() {
        let unnamedHome = account("me@home.test", email: "me@home.test", organization: "home-org")
        let unnamedTwin = account("me@home.test", email: "me@home.test", organization: "twin-org")
        let named = account("Home", email: "me@home.test", organization: "third-org", name: "Home")
        let alone = account("solo@x.test", email: "solo@x.test", organization: "solo-org")
        let none = account("abc12345", email: nil, organization: "none-org")
        let all = [unnamedHome, unnamedTwin, named, alone, none]

        #expect(AccountPicking.detail(named, among: all) == "me@home.test")
        #expect(AccountPicking.detail(alone, among: all) == nil)
        #expect(AccountPicking.detail(unnamedHome, among: all) == "Another account has this e-mail address. Name it to tell them apart.")
        #expect(AccountPicking.detail(unnamedHome, among: [unnamedHome, named]) == nil)
        #expect(AccountPicking.detail(none, among: all) == "Unknown e-mail address")
        #expect(AccountPicking.detail(work, among: everyone) == "me@work.test")
    }

    @Test("The count is out of every account offered, and ignores picks no longer offered")
    func summary() {
        #expect(AccountPicking.summary(picked: [], among: everyone) == "0 of 5 selected")
        #expect(AccountPicking.summary(picked: [work.member, "gone/org"], among: everyone) == "1 of 5 selected")
        #expect(AccountPicking.summary(picked: Set(everyone.map(\.member)), among: everyone) == "5 of 5 selected")
    }
}

@Suite("Names in a sentence")
struct NameListTests {
    @Test("Up to two names are all named")
    func fewNames() {
        #expect(NameList.sentence([]) == "")
        #expect(NameList.sentence(["Work"]) == "Work")
        #expect(NameList.sentence(["Work", "Acme team"]) == "Work and Acme team")
    }

    @Test("Past two names the rest is counted")
    func manyNames() {
        #expect(NameList.sentence(["Work", "Acme team", "Personal"]) == "Work, Acme team and 1 more")
        #expect(NameList.sentence(["Work", "Acme team", "Personal", "Studio", "Client A", "Client B"]) == "Work, Acme team and 4 more")
    }
}

@Suite("To Do cards that start unfolded")
struct TodoFoldingTests {
    private func todo(_ labels: [String]) -> [TodoList.Account] {
        labels.map {
            TodoList.Account(account: $0, organization: "org", member: "\($0)/org", label: $0, signedIn: false, items: [])
        }
    }

    @Test("No accounts: nothing unfolds and nothing folds")
    func none() {
        #expect(TodoFolding.initiallyUnfolded([], openAccount: nil).isEmpty)
        #expect(TodoFolding.initiallyUnfolded([], openAccount: "Work/org").isEmpty)
        #expect(!TodoFolding.folds([]))
    }

    @Test("One or two accounts: every card is unfolded, with or without an open account")
    func oneOrTwo() {
        let one = todo(["Work"])
        let two = todo(["Work", "Personal"])
        #expect(TodoFolding.initiallyUnfolded(one, openAccount: nil) == ["Work/org"])
        #expect(TodoFolding.initiallyUnfolded(one, openAccount: "Personal/org") == ["Work/org"])
        #expect(TodoFolding.initiallyUnfolded(two, openAccount: nil) == ["Work/org", "Personal/org"])
        #expect(TodoFolding.initiallyUnfolded(two, openAccount: "Personal/org") == ["Work/org", "Personal/org"])
        #expect(!TodoFolding.folds(one))
        #expect(!TodoFolding.folds(two))
    }

    @Test("Many accounts: only the first is unfolded without an open account")
    func manyWithoutOpen() {
        let many = todo(["Acme team", "Personal", "Studio", "Client A"])
        #expect(TodoFolding.folds(many))
        #expect(TodoFolding.initiallyUnfolded(many, openAccount: nil) == ["Acme team/org"])
    }

    @Test("Many accounts: the open account is unfolded when it is in the list, else the first")
    func manyWithOpen() {
        let many = todo(["Acme team", "Personal", "Studio"])
        #expect(TodoFolding.initiallyUnfolded(many, openAccount: "Studio/org") == ["Studio/org"])
        #expect(TodoFolding.initiallyUnfolded(many, openAccount: "Elsewhere/org") == ["Acme team/org"])
    }
}

@Suite("Taking an account out of a sync profile")
struct ProfileMemberRemovalTests {
    private func profile(_ count: Int) -> SyncProfiles.Profile {
        SyncProfiles.Profile(name: "work", accounts: (0..<count).map { index in
            SyncProfiles.Member(
                account: "a\(index)", label: "Account \(index)", name: nil, email: nil,
                organization: "o", member: "a\(index)/o", signedIn: false
            )
        })
    }

    @Test("A profile keeps at least two accounts; with two, the profile is removed instead")
    func keepsTwo() {
        #expect(profile(3).removeMemberProblem == nil)
        #expect(profile(2).removeMemberProblem == "A sync profile needs at least two accounts. Remove the profile instead.")
        #expect(profile(1).removeMemberProblem == "A sync profile needs at least two accounts. Remove the profile instead.")
    }
}

@Suite("Organizations of one account")
struct AccountLabelsTests {
    @Test("Organizations of one account are numbered by organization id; others stay as they are")
    func numbered() {
        let labels = AccountLabels(members: ["a/zeta", "b/o", "a/alpha", "a/alpha"])
        #expect(labels.label("Work", member: "a/alpha") == "Work (organization 1)")
        #expect(labels.label("Work", member: "a/zeta") == "Work (organization 2)")
        #expect(labels.label("Personal", member: "b/o") == "Personal")
        #expect(labels.label("Unknown", member: "c/o") == "Unknown")
        #expect(labels.label("Odd", member: "no-slash") == "Odd")
        #expect(AccountLabels(members: []).label("Work", member: "a/alpha") == "Work")
    }

    @Test("An organization goes by its name when the tool knows it")
    func named() {
        let labels = AccountLabels(
            members: ["a/alpha", "a/zeta", "a/omega", "b/alpha"],
            organizationNames: ["alpha": "Acme", "b-only": "Other"]
        )
        #expect(labels.label("Work", member: "a/alpha") == "Work (Acme)")
        #expect(labels.label("Work", member: "a/omega") == "Work (organization 2)")
        #expect(labels.label("Work", member: "a/zeta") == "Work (organization 3)")
        // One organization: nothing to tell apart, so no name is added.
        #expect(labels.label("Personal", member: "b/alpha") == "Personal")
    }

    @Test("Two organizations of one account with the same name are numbered")
    func sameName() {
        let labels = AccountLabels(members: ["a/alpha", "a/zeta"], organizationNames: ["alpha": "Acme", "zeta": "Acme"])
        #expect(labels.label("Work", member: "a/alpha") == "Work (organization 1)")
        #expect(labels.label("Work (Acme)", member: "a/zeta") == "Work (organization 2)")
    }
}

@Suite("Who an account is, in a tooltip")
struct AccountIdentityTests {
    @Test("The person's name comes before the address, unless the account has a name of its own")
    func tooltip() {
        #expect(AccountIdentity.tooltip(name: nil, fullName: "Sam Example", email: "me@work.test") == "Sam Example, me@work.test")
        #expect(AccountIdentity.tooltip(name: "Work", fullName: "Sam Example", email: "me@work.test") == "me@work.test")
        #expect(AccountIdentity.tooltip(name: " ", fullName: "Sam Example", email: nil) == "Sam Example")
        #expect(AccountIdentity.tooltip(name: nil, fullName: nil, email: "me@work.test") == "me@work.test")
        #expect(AccountIdentity.tooltip(name: "Work", fullName: "Sam Example", email: nil) == "Unknown e-mail address")
        #expect(AccountIdentity.tooltip(name: nil, fullName: nil, email: nil) == "Unknown e-mail address")
    }

    @Test("Rows without an organization or without a name add no name")
    func names() {
        let names = AccountIdentity.organizationNames([("alpha", "Acme"), ("zeta", nil), (nil, "Lost"), ("alpha", "Acme")])
        #expect(names == ["alpha": "Acme"])
    }
}

@Suite("One save at a time")
struct InFlightTests {
    @Test("A second start while the first runs is refused")
    func once() {
        var saving = InFlight()
        let first = saving.start()
        let second = saving.start()
        #expect(first)
        #expect(!second)
        #expect(saving.isRunning)
        saving.finish()
        let again = saving.start()
        #expect(again)
    }
}

/// Every screen reads account labels from one set of members, whatever order the lists load in.
@MainActor
@Suite("One set of known members")
struct KnownMembersTests {
    @Test("Lists that load in another order give the same labels")
    func order() {
        var accountsList: [String] = []
        var connectorList: [String] = []
        let first = KnownMembers()
        first.register { accountsList }
        first.register { connectorList }
        let second = KnownMembers()
        second.register { connectorList }
        second.register { accountsList }

        connectorList = ["a/zeta"]
        let early = first.labels.label("Work", member: "a/zeta")
        #expect(early == second.labels.label("Work", member: "a/zeta"))
        accountsList = ["a/alpha", "b/o"]
        #expect(first.labels.label("Work", member: "a/zeta") == "Work (organization 2)")
        #expect(second.labels.label("Work", member: "a/zeta") == "Work (organization 2)")
        #expect(first.labels.label("Work", member: "a/alpha") == second.labels.label("Work", member: "a/alpha"))
    }

    @Test("A name of an organization that a list learns later shows at once")
    func namesArriveLater() {
        var names: [String: String] = [:]
        let known = KnownMembers()
        known.register { ["a/alpha", "a/zeta"] }
        known.registerOrganizationNames { names }
        #expect(known.labels.label("Work", member: "a/zeta") == "Work (organization 2)")
        names = ["zeta": "Acme"]
        #expect(known.labels.label("Work", member: "a/zeta") == "Work (Acme)")
        #expect(known.labels.label("Work", member: "a/alpha") == "Work (organization 1)")
    }
}

@Suite("Labels the tool already told apart")
struct ToolLabelTests {
    @Test("The start of an organization id the tool added makes way for the number")
    func theOrganizationIDGoes() {
        let labels = AccountLabels(members: ["a/3ab1ac9b-1", "a/c4c4271d-2"])
        #expect(labels.label("Work (org 3ab1ac9b)", member: "a/3ab1ac9b-1") == "Work (organization 1)")
        #expect(labels.label("Work (org c4c4271d)", member: "a/c4c4271d-2") == "Work (organization 2)")
    }

    @Test("The name of an organization the tool added is not shown twice")
    func theOrganizationNameIsShownOnce() {
        let labels = AccountLabels(members: ["a/3ab1ac9b-1", "a/c4c4271d-2"], organizationNames: ["3ab1ac9b-1": "Acme"])
        #expect(labels.label("Work (Acme)", member: "a/3ab1ac9b-1") == "Work (Acme)")
        #expect(labels.label("Work (org 3ab1ac9b)", member: "a/3ab1ac9b-1") == "Work (Acme)")
        #expect(labels.label("Work (org c4c4271d)", member: "a/c4c4271d-2") == "Work (organization 2)")
        #expect(AccountLabels.withoutOrganization("(Acme)", named: "Acme") == "(Acme)")
    }

    @Test("A name that only looks like it is kept")
    func otherBracketsStay() {
        #expect(AccountLabels.withoutOrganizationID("Work (org chart)") == "Work (org chart)")
        #expect(AccountLabels.withoutOrganizationID("Work (team)") == "Work (team)")
        #expect(AccountLabels.withoutOrganizationID("Work") == "Work")
    }
}
