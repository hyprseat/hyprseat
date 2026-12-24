pragma Singleton

import QtQuick
import Quickshell

// Where Hyprseat's guide, source and issues are; and folders of yours.
Singleton {
    readonly property string source: "https://github.com/hyprseat/hyprseat"
    // the documentation site, in the interface's language
    readonly property string guide: "https://hyprseat.github.io/hyprseat/" + (T.lang === "it" ? "it/" : "")
    readonly property string issues: source + "/issues/new/choose"

    // Opens a folder in the file manager: its name may have a # or a %, as a stick's can
    function folder(path: string): void {
        Qt.openUrlExternally("file://" + path.split("/").map(encodeURIComponent).join("/"));
    }
}
