import QtQuick
import qs.services

// Hyprseat's mark: two screens, the one behind in the text colour, the one in front in the
// primary.
Canvas {
    id: root

    property real side: 26
    property color back: Theme.on
    property color front: Theme.p

    implicitWidth: Theme.px(side)
    implicitHeight: Theme.px(side)
    onBackChanged: requestPaint()
    onFrontChanged: requestPaint()
    onWidthChanged: requestPaint()
    Accessible.ignored: true

    onPaint: {
        const c = getContext("2d");
        const k = width / 22;
        c.reset();
        c.scale(k, k);
        c.lineWidth = 1.6;
        function rect(x, y) {
            c.beginPath();
            c.roundedRect(x, y, 12, 9, 2, 2);
        }
        // the one behind, hidden where the one in front is
        c.save();
        c.beginPath();
        c.rect(0, 0, 22, 22);
        c.rect(20.5, 8.5, -12, 9);
        c.clip();
        c.strokeStyle = root.back;
        rect(1.5, 4.5);
        c.stroke();
        c.restore();
        c.strokeStyle = root.front;
        rect(8.5, 8.5);
        c.stroke();
    }
}
