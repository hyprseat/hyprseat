import QtQuick
import qs.services

// A surface a step above the page: pages are made of these.
Rectangle {
    property int level: 1

    radius: Theme.px(24)
    color: level === 0 ? Theme.c0 : level === 2 ? Theme.c2 : level === 3 ? Theme.c3 : Theme.c1
}
