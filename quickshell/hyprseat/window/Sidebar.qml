pragma ComponentBehavior: Bound

import QtQuick
import QtQuick.Layouts
import qs.services
import qs.components

// The window's left side: who you are, search, the sections with what each holds, the guide and
// the settings.
Item {
    id: root

    readonly property var mySeat: Service.onMain ? null : Model.seat(Service.mySeat)

    ColumnLayout {
        anchors.fill: parent
        anchors.topMargin: Theme.px(18)
        anchors.bottomMargin: Theme.px(14)
        anchors.leftMargin: Theme.px(12)
        anchors.rightMargin: Theme.px(12)
        spacing: Theme.px(4)

        RowLayout {
            Layout.leftMargin: Theme.px(10)
            Layout.topMargin: Theme.px(2)
            Layout.bottomMargin: Theme.px(14)
            spacing: Theme.px(10)

            Logo {
                side: 26
            }
            Txt {
                style: "t2"
                text: "Hyprseat"
            }
        }

        // who you are
        Rectangle {
            Layout.fillWidth: true
            Layout.bottomMargin: Theme.px(8)
            implicitHeight: who.implicitHeight + Theme.px(20)
            radius: Theme.px(18)
            color: Theme.c1

            RowLayout {
                id: who

                anchors.fill: parent
                anchors.margins: Theme.px(10)
                spacing: Theme.px(10)

                Avatar {
                    user: Service.me
                    side: 36
                    colour: root.mySeat ? root.mySeat.colour : 1
                }

                ColumnLayout {
                    Layout.fillWidth: true
                    spacing: 0

                    Txt {
                        Layout.fillWidth: true
                        text: Service.me
                        font.weight: Font.Medium
                    }
                    Txt {
                        Layout.fillWidth: true
                        style: "sub"
                        text: {
                            const where = root.mySeat ? root.mySeat.seat + " · " + root.mySeat.outputs.map(o => Model.outputNameOf(o)).join(", ") : T.tr("Main");
                            return Service.admin ? T.f("admin · {where}", { where: where }) : where;
                        }
                    }
                }

                Icon {
                    visible: !Service.admin
                    name: "visibility"
                    size: 18
                    color: Theme.onv
                    Accessible.ignored: false
                    Accessible.name: T.tr("Read only")

                    HoverHandler {
                        id: roHover
                    }
                    Tip {
                        text: T.tr("Read only: only an admin changes things here")
                        shown: roHover.hovered
                    }
                }
            }
        }

        // search
        NavButton {
            Layout.bottomMargin: Theme.px(8)
            implicitHeight: Theme.px(40)
            icon: "search"
            label: T.tr("Search")
            plain: true
            boxed: true
            onClicked: Nav.ask("search")

            Rectangle {
                anchors.right: parent.right
                anchors.rightMargin: Theme.px(10)
                anchors.verticalCenter: parent.verticalCenter
                implicitWidth: key.implicitWidth + Theme.px(12)
                implicitHeight: key.implicitHeight + Theme.px(4)
                radius: Theme.px(6)
                color: Theme.c3

                Txt {
                    id: key

                    anchors.centerIn: parent
                    style: "mono"
                    size: 11
                    color: Theme.onv
                    text: "Ctrl K"
                }
            }
        }

        Repeater {
            model: [
                { id: "seats", label: T.tr("Seats"), icon: "chair", count: Model.seats.length + 1 },
                { id: "screens", label: T.tr("Screens"), icon: "desktop_windows", count: Service.outputs.filter(o => o.connected).length },
                { id: "devices", label: T.tr("Devices"), icon: "keyboard", count: Service.devices.filter(d => d.present && (d.kinds || [])[0] !== "port").length },
                { id: "drives", label: T.tr("Drives"), icon: "usb", count: Service.media.length + Service.devices.filter(d => d.present && Model.kind(d) === "storage" && !Service.media.some(m => m.device === d.id)).length },
                { id: "setups", label: T.tr("Setups"), icon: "bookmarks", count: Service.setups.length },
                { id: "people", label: T.tr("People"), icon: "group", count: new Set((Service.policy.admins || []).concat(Service.policy.users || [])).size },
                { id: "system", label: T.tr("System"), icon: "monitor_heart", count: Doctor.problems, warn: true }
            ]

            delegate: NavButton {
                required property var modelData

                icon: modelData.icon
                label: modelData.label
                current: Nav.page === modelData.id || (modelData.id === "seats" && (Nav.page === "seat" || Nav.page === "layout"))
                count: modelData.count
                warn: !!modelData.warn
                onClicked: Nav.open(modelData.id)
            }
        }

        Item {
            Layout.fillHeight: true
        }

        NavButton {
            implicitHeight: Theme.px(40)
            icon: "menu_book"
            label: T.tr("Guide")
            plain: true
            external: true
            onClicked: Qt.openUrlExternally(Links.guide)
        }

        NavButton {
            icon: "settings"
            label: T.tr("Settings")
            current: Nav.page === "settings"
            onClicked: Nav.open("settings")
        }
    }

    // a section in the list
    component NavButton: Item {
        id: nb

        property string icon
        property string label
        property bool current: false
        property int count: -1
        property bool warn: false
        property bool plain: false
        property bool boxed: false
        property bool external: false

        signal clicked

        Layout.fillWidth: true
        implicitHeight: Theme.px(44)
        activeFocusOnTab: true
        Accessible.role: Accessible.Button
        Accessible.name: label
        Keys.onReturnPressed: clicked()
        Keys.onSpacePressed: clicked()

        Rectangle {
            anchors.fill: parent
            radius: Theme.px(14)
            color: nb.current ? Theme.sc : nb.boxed ? Theme.c2 : "transparent"

            Rectangle {
                anchors.fill: parent
                radius: parent.radius
                color: Theme.on
                opacity: area.pressed ? 0.12 : area.containsMouse && !nb.current ? 0.06 : 0
            }
            Rectangle {
                anchors.fill: parent
                radius: parent.radius
                color: "transparent"
                border.width: 2
                border.color: Theme.p
                visible: nb.activeFocus
            }
        }

        RowLayout {
            anchors.fill: parent
            anchors.leftMargin: Theme.px(nb.boxed ? 12 : 14)
            anchors.rightMargin: Theme.px(14)
            spacing: Theme.px(nb.boxed ? 10 : 12)

            Icon {
                name: nb.icon
                size: nb.boxed ? 19 : 20
                fill: nb.current
                color: nb.current ? Theme.onsc : nb.plain ? Theme.onv : Theme.on
            }
            Txt {
                Layout.fillWidth: true
                text: nb.label
                font.weight: nb.plain ? Font.Normal : Font.Medium
                color: nb.current ? Theme.onsc : nb.plain ? Theme.onv : Theme.on
            }
            Icon {
                visible: nb.external
                name: "open_in_new"
                size: 16
                color: Theme.onv
            }
            // what it holds; System's problems as a badge
            Txt {
                visible: nb.count >= 0 && !nb.warn
                text: nb.count
                size: 12
                color: Theme.onv
            }
            Rectangle {
                visible: nb.warn && nb.count > 0
                implicitWidth: Math.max(Theme.px(20), badge.implicitWidth + Theme.px(12))
                implicitHeight: Theme.px(20)
                radius: height / 2
                color: Theme.warnc

                Txt {
                    id: badge

                    anchors.centerIn: parent
                    text: nb.count
                    size: 11
                    font.weight: Font.DemiBold
                    color: Theme.onwarnc
                }
            }
        }

        MouseArea {
            id: area

            anchors.fill: parent
            hoverEnabled: true
            cursorShape: Qt.PointingHandCursor
            onClicked: nb.clicked()
        }
    }
}
