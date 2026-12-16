pragma Singleton

import QtQuick
import Quickshell

// Where Hyprseat's guide, source and issues are.
Singleton {
    readonly property string source: "https://github.com/hyprseat/hyprseat"
    readonly property string guide: source + "/tree/main/docs"
    readonly property string issues: source + "/issues/new/choose"
}
