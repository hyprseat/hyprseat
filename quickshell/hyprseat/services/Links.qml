pragma Singleton

import QtQuick
import Quickshell

// Where Hyprseat's guide, source and issues are.
Singleton {
    readonly property string source: "https://github.com/hyprseat/hyprseat"
    // the documentation site, in the interface's language
    readonly property string guide: "https://hyprseat.github.io/hyprseat/" + (T.lang === "it" ? "it/" : "")
    readonly property string issues: source + "/issues/new/choose"
}
