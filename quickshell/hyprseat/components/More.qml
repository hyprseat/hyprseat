import QtQuick
import qs.services

// More of a Flickable under its bottom edge: it fades out there instead of looking cut. A sibling of
// what the Flickable is in, over it.
Rectangle {
    id: root

    required property Flickable view
    property color over: Theme.c1    // what the Flickable lies on

    x: view.x
    y: view.y + view.height - height
    width: view.width
    height: Theme.px(32)
    visible: view.contentY + view.height < view.contentHeight - Theme.px(2)
    gradient: Gradient {
        GradientStop {
            position: 0
            color: Theme.alpha(root.over, 0)
        }
        GradientStop {
            position: 1
            color: root.over
        }
    }
}
