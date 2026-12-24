pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// The people: who may sit at a seat and who runs them, by role (admins, seat users, those who
// lend their screens, the login screen's account); adding someone by user name with a role,
// taking a role away; and what someone at a seat cannot do.
Page {
    id: page

    readonly property bool admin: Service.admin
    readonly property var policy: Service.policy || {}
    readonly property var admins: policy.admins || []
    readonly property var users: policy.users || []
    readonly property var lenders: policy.lenders || []
    property var accounts: []
    property string q: ""
    property string role: "user"
    // accounts of this computer with no role yet
    readonly property var free: accounts.map(a => a.name).filter(n => !admins.includes(n) && !users.includes(n) && !lenders.includes(n) && n !== policy.greeter)

    function fetchAccounts(): void {
        Service.ask("accounts", null, r => page.accounts = r.ok ? r.accounts || [] : []);
    }
    function sessionOf(u: string): var {
        return Service.sessions.find(x => x.user === u && x["class"] === "user") || null;
    }
    function fullName(u: string): string {
        const a = page.accounts.find(x => x.name === u);
        return a && a.full_name && a.full_name.toLowerCase() !== u.toLowerCase() ? a.full_name : "";
    }
    function add(): void {
        const name = page.q.trim();
        if (!name)
            return;
        Service.act("policy-edit", { add: true, role: page.role, name: name }, () => {
            Notify.show(T.f("{name} added", { name: name }));
            page.q = "";
        });
    }
    function remove(role: string, u: string): void {
        const what = { admin: T.f("{name} will no longer be an admin.", { name: u }), user: T.f("{name} will no longer sit at a seat. A seat they are at now keeps running until it stops.", { name: u }), lender: T.f("{name} will no longer lend their screens.", { name: u }) }[role];
        Nav.ask("confirm", {
            title: T.f("Take away {name}?", { name: u }),
            text: what,
            icon: "person_remove",
            action: T.tr("Take away"),
            run: () => Service.act("policy-edit", { add: false, role: role, name: u }, () => Notify.show(T.f("{name} taken away", { name: u })))
        });
    }

    Component.onCompleted: page.fetchAccounts()

    title: T.tr("People")
    summary: T.tr("Who can sit at a seat, and who runs them.")

    // ---- adding ----
    Card {
        Layout.fillWidth: true
        visible: page.admin
        radius: Theme.px(24)
        implicitHeight: addRow.implicitHeight + Theme.px(24)

        RowLayout {
            id: addRow

            anchors.fill: parent
            anchors.margins: Theme.px(12)
            spacing: Theme.px(10)

            Field {
                id: nameField

                Layout.fillWidth: true
                radius: height / 2
                icon: "person_add"
                hint: T.tr("User name of an account of this computer")
                text: page.q
                onTextChanged: page.q = text

                Connections {
                    target: nameField.input

                    function onAccepted(): void {
                        page.add();
                    }
                }
            }
            Seg {
                implicitHeight: Theme.px(44)
                label: T.tr("As")
                value: page.role
                options: [
                    { value: "user", label: T.tr("User") },
                    { value: "admin", label: T.tr("Admin") }
                ]
                onPicked: v => page.role = v
            }
            Btn {
                kind: "fill"
                text: T.tr("Add")
                enabled: page.q.trim() !== ""
                onClicked: page.add()
            }
        }
    }
    Flow {
        Layout.fillWidth: true
        Layout.topMargin: -Theme.px(8)
        Layout.leftMargin: Theme.px(12)
        visible: page.admin && page.q === "" && page.free.length > 0
        spacing: Theme.px(6)

        Txt {
            height: Theme.px(28)
            verticalAlignment: Text.AlignVCenter
            style: "sub"
            text: T.tr("Accounts with no role:")
        }
        Repeater {
            model: page.free

            delegate: Btn {
                required property string modelData

                kind: "out"
                size: "sm"
                implicitHeight: Theme.px(28)
                text: modelData
                tip: page.fullName(modelData)
                onClicked: page.q = modelData
            }
        }
    }

    // ---- the roles, in two columns or (in a narrow window) one ----
    GridLayout {
        Layout.fillWidth: true
        columns: page.narrow ? 1 : 2
        columnSpacing: Theme.px(14)
        rowSpacing: Theme.px(14)

        ColumnLayout {
            Layout.fillWidth: true
            Layout.preferredWidth: 1
            Layout.alignment: Qt.AlignTop
            spacing: Theme.px(14)

            Group {
                icon: "admin_panel_settings"
                title: T.tr("Admin")
                what: T.tr("They create and stop the seats, lend the screens, move the devices.")
                role: "admin"
                people: page.admins
            }
            Group {
                icon: "screen_share"
                title: T.tr("They lend screens")
                what: T.tr("Their sessions can give their own screens to the seats.")
                role: "lender"
                people: page.lenders
            }
        }
        ColumnLayout {
            Layout.fillWidth: true
            Layout.preferredWidth: 1
            Layout.alignment: Qt.AlignTop
            spacing: Theme.px(14)

            Group {
                icon: "chair"
                title: T.tr("Seat users")
                what: T.tr("They sit at a seat with their own account and their own desktop.")
                role: "user"
                people: page.users
            }
            Group {
                icon: "login"
                title: T.tr("Login screen")
                what: T.tr("The account that shows the login on the seats. It owns nothing else.")
                role: "greeter"
                people: page.policy.greeter ? [page.policy.greeter] : []
            }
        }
    }

    // ---- what a seat cannot ----
    Rectangle {
        Layout.fillWidth: true
        implicitHeight: cantCol.implicitHeight + Theme.px(36)
        radius: Theme.px(24)
        color: "transparent"
        border.width: 1
        border.color: Theme.olv

        ColumnLayout {
            id: cantCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(18)
            anchors.leftMargin: Theme.px(20)
            anchors.rightMargin: Theme.px(20)
            spacing: Theme.px(12)

            Txt {
                style: "t3"
                text: T.tr("Someone at a seat cannot")
            }
            GridLayout {
                Layout.fillWidth: true
                columns: 2
                columnSpacing: Theme.px(20)
                rowSpacing: Theme.px(10)

                Repeater {
                    model: [T.tr("Suspend, restart or turn off the computer"), T.tr("Take a device or a screen"), T.tr("See the drives and the audio of the other seats"), T.tr("Sign in with an account not theirs")]

                    delegate: RowLayout {
                        required property string modelData

                        Layout.fillWidth: true
                        Layout.preferredWidth: 1
                        spacing: Theme.px(10)
                        Icon {
                            Layout.alignment: Qt.AlignTop
                            name: "block"
                            size: 18
                            color: Theme.err
                        }
                        Txt {
                            Layout.fillWidth: true
                            size: 13.5
                            color: Theme.onv
                            wrapMode: Text.Wrap
                            text: modelData
                        }
                    }
                }
            }
            Txt {
                Layout.fillWidth: true
                style: "sub"
                wrapMode: Text.Wrap
                textFormat: Text.RichText
                text: T.f("In this window they change only what is theirs: their sticks, where their seat’s screens go, its keyboard layout. The rules are in {file}.", { file: "<span style=\"font-family:'" + Theme.mono + "'; color:" + Theme.on + "\">/etc/hyprseat/policy.conf</span>" })
            }
        }
    }

    // one role, and who has it
    component Group: Card {
        id: group

        property string icon
        property string title
        property string what
        property string role
        property var people: []

        Layout.fillWidth: true
        radius: Theme.px(24)
        implicitHeight: gCol.implicitHeight + Theme.px(32)
        Accessible.role: Accessible.Grouping
        Accessible.name: title

        ColumnLayout {
            id: gCol

            anchors.left: parent.left
            anchors.right: parent.right
            anchors.top: parent.top
            anchors.margins: Theme.px(16)
            spacing: Theme.px(10)

            RowLayout {
                Layout.fillWidth: true
                Layout.leftMargin: Theme.px(4)
                Layout.rightMargin: Theme.px(4)
                spacing: Theme.px(10)
                Icon {
                    name: group.icon
                    color: Theme.p
                }
                Txt {
                    Layout.fillWidth: true
                    style: "t3"
                    text: group.title
                }
                Txt {
                    style: "sub"
                    text: group.people.length
                }
            }
            Txt {
                Layout.fillWidth: true
                Layout.leftMargin: Theme.px(4)
                style: "sub"
                wrapMode: Text.Wrap
                text: group.what
            }
            Txt {
                Layout.leftMargin: Theme.px(4)
                visible: group.people.length === 0
                style: "sub"
                font.italic: true
                text: T.tr("Nobody")
            }

            Repeater {
                model: group.people

                delegate: RowLayout {
                    id: person

                    required property string modelData
                    readonly property string u: modelData
                    readonly property var at: Model.seatOfUser(u)
                    readonly property var sess: page.sessionOf(u)
                    readonly property bool greeter: group.role === "greeter"
                    readonly property string lock: greeter ? T.tr("Managed by Hyprseat") : group.role === "admin" && page.admins.length === 1 ? (u === Service.me ? T.tr("You are the only admin: you cannot take yourself away") : T.tr("The only admin: they cannot be taken away")) : ""

                    Layout.fillWidth: true
                    Layout.topMargin: Theme.px(4)
                    Layout.bottomMargin: Theme.px(4)
                    Layout.leftMargin: Theme.px(4)
                    spacing: Theme.px(12)

                    Avatar {
                        side: 36
                        user: person.u
                        colour: person.greeter ? 0 : Model.personColour(person.u)
                    }
                    ColumnLayout {
                        Layout.fillWidth: true
                        spacing: 0
                        Txt {
                            Layout.fillWidth: true
                            font.weight: Font.Medium
                            elide: Text.ElideRight
                            text: person.u + (page.fullName(person.u) ? "  · " + page.fullName(person.u) : "")
                        }
                        Txt {
                            Layout.fillWidth: true
                            visible: text !== ""
                            style: "sub"
                            elide: Text.ElideRight
                            text: {
                                if (person.greeter)
                                    return T.tr("System account, made at installation");
                                if (group.role === "admin" && person.u === Service.me)
                                    return T.tr("you");
                                // whether someone else is in, and where, is theirs: admins see it
                                if (!page.admin && person.u !== Service.me)
                                    return "";
                                if (group.role === "lender")
                                    return person.sess && person.sess.seat === "seat0" ? T.tr("From the main seat") : T.tr("Not signed in");
                                return person.sess ? T.tr("In a session") : T.tr("Not signed in");
                            }
                        }
                    }
                    RowLayout {
                        visible: group.role === "user" && !!person.at
                        spacing: Theme.px(6)
                        SeatChip {
                            size: "s"
                            number: person.at ? person.at.number : 1
                            colour: person.at ? person.at.colour : 1
                        }
                        Txt {
                            style: "sub"
                            text: person.at ? person.at.seat : ""
                        }
                    }
                    Btn {
                        visible: page.admin && person.lock === ""
                        kind: "ghost"
                        size: "sm"
                        icon: "close"
                        tip: T.f("Take away {name}", { name: person.u })
                        onClicked: page.remove(group.role, person.u)
                    }
                    Icon {
                        visible: person.lock !== ""
                        Layout.rightMargin: Theme.px(7)
                        name: "lock"
                        size: 18
                        color: Theme.onv
                        Accessible.name: person.lock
                        Tip {
                            text: person.lock
                            shown: lockHover.hovered
                        }
                        HoverHandler {
                            id: lockHover
                        }
                    }
                }
            }
        }
    }
}
