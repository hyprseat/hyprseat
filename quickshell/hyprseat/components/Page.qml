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

    contentHeight: column.implicitHeight + Theme.px(60)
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

        RowLayout {
            id: head

            Layout.fillWidth: true
            spacing: Theme.px(12)
            visible: root.title !== ""

            ColumnLayout {
                Layout.fillWidth: true
                Layout.alignment: Qt.AlignBottom
                spacing: Theme.px(4)

                Txt {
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

    // the sections come in from below, one after the other
    function play(): void {
        arrive.play();
    }
    Arrive {
        id: arrive

        column: column
    }

    Component.onCompleted: play()
}
