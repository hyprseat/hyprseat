import QtQuick
import QtQuick.Layouts
import qs.services

// A page of the window: its title and summary, actions on the right, then its sections, which
// come in one after the other when the page is shown.
Flickable {
    id: root

    property string title
    property string summary
    default property alias content: column.data
    property alias actions: actionRow.data
    property alias header: head
    // the window's bottom under the snacks and banners, and what the page itself floats there
    property real covered: Nav.covered
    // a narrow window: one column, and less in a row
    readonly property bool narrow: width < Theme.px(760)

    contentHeight: column.implicitHeight + Theme.px(60) + covered
    contentWidth: width
    clip: true
    boundsBehavior: Flickable.StopAtBounds
    flickableDirection: Flickable.VerticalFlick
    // the keys that scroll it, when what has the focus does not take them
    focus: true
    Keys.onPressed: e => {
        const page = height - Theme.px(80);
        const top = Math.max(0, contentHeight - height);
        let y = -1;
        if (e.key === Qt.Key_PageDown)
            y = contentY + page;
        else if (e.key === Qt.Key_PageUp)
            y = contentY - page;
        else if (e.key === Qt.Key_Home && !(e.modifiers & Qt.ShiftModifier))
            y = 0;
        else if (e.key === Qt.Key_End && !(e.modifiers & Qt.ShiftModifier))
            y = top;
        if (y < 0 && e.key !== Qt.Key_PageUp && e.key !== Qt.Key_Home)
            return;
        contentY = Math.max(0, Math.min(top, y));
        e.accepted = true;
    }

    ColumnLayout {
        id: column

        x: Theme.px(32)
        y: Theme.px(28)
        width: root.width - Theme.px(64)
        spacing: Theme.px(22)

        GridLayout {
            id: head

            // what the page does goes under its title where there is no room beside it
            columns: actionRow.implicitWidth + columnSpacing + Math.max(titled.implicitWidth, Theme.px(260)) > column.width ? 1 : 2
            Layout.fillWidth: true
            columnSpacing: Theme.px(12)
            rowSpacing: Theme.px(14)
            visible: root.title !== ""

            ColumnLayout {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignBottom
                spacing: Theme.px(4)

                Txt {
                    id: titled

                    Layout.fillWidth: true
                    style: "t1"
                    text: root.title
                    Accessible.role: Accessible.Heading
                }

                Txt {
                    Layout.fillWidth: true
                    visible: root.summary !== ""
                    style: "sub"
                    size: 13.5
                    wrapMode: Text.Wrap
                    text: root.summary
                }
            }

            RowLayout {
                id: actionRow

                Layout.alignment: Qt.AlignBottom
                spacing: Theme.px(12)
            }
        }
    }

    // when something comes over the bottom and the page was at its end, the page rises with it:
    // its last row stays in sight; when it goes, the page settles back
    property real lastCovered: 0
    onCoveredChanged: {
        const was = root.lastCovered;
        root.lastCovered = root.covered;
        const end = column.implicitHeight + Theme.px(60);
        if (root.covered > was && root.contentY + root.height >= end + was - Theme.px(2)) {
            rise.to = Math.max(0, end + root.covered - root.height);
            rise.restart();
        } else if (root.covered < was) {
            root.returnToBounds();
        }
    }
    NumberAnimation {
        id: rise

        target: root
        property: "contentY"
        duration: Theme.d2
        easing.type: Easing.BezierSpline
        easing.bezierCurve: Theme.emph
    }

    InSight {
        view: root
        covered: root.covered
    }

    // the sections come in from below, one after the other
    function play(): void {
        arrive.play();
    }
    Arrive {
        id: arrive

        column: column
    }

    Component.onCompleted: {
        lastCovered = covered;
        play();
    }
}
