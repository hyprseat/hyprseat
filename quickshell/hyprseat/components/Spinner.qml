import QtQuick
import qs.services

// Something is being done.
Icon {
    name: "progress_activity"
    color: Theme.p

    RotationAnimation on rotation {
        running: !Theme.still
        from: 0
        to: 360
        duration: 1000
        loops: Animation.Infinite
    }
}
