import QtQuick
import qs.services

// The rows of `column` come in from below, one after the other (Theme.stagger apart, the first
// after `after` ms), with the motion's own times and curve; not at all when the system asks for
// less movement. `play()` when they are shown.
QtObject {
    id: root

    property Item column
    property int after: 0

    function play(): void {
        if (Theme.still || !root.column)
            return;
        let i = 0;
        for (const child of root.column.children) {
            if (!child.visible)
                continue;
            slide.createObject(child, { target: child, delay: root.after + i * Theme.stagger }).start();
            i++;
        }
    }

    property Component slide: Component {
        SequentialAnimation {
            id: anim

            property Item target
            property int delay
            property Translate shift: Translate {
                y: Theme.px(16)
            }

            Component.onCompleted: target.transform = [shift]

            PropertyAction {
                target: anim.target
                property: "opacity"
                value: 0
            }
            PauseAnimation {
                duration: anim.delay
            }
            ParallelAnimation {
                NumberAnimation {
                    target: anim.target
                    property: "opacity"
                    from: 0
                    to: 1
                    duration: Theme.d3
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.emph
                }
                NumberAnimation {
                    target: anim.shift
                    property: "y"
                    to: 0
                    duration: Theme.d3
                    easing.type: Easing.BezierSpline
                    easing.bezierCurve: Theme.emph
                }
            }
            onFinished: {
                target.transform = [];
                destroy();
            }
        }
    }
}
