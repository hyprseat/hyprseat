pragma Singleton

import QtQuick
import Quickshell

// The interface's words in the user's language, from the same gettext catalogs as the rest of
// Hyprseat (gui/po), which the bridge hands over (`strings`). English is the source.
//   T.tr("Seats")                       a word
//   T.f("{seat} stopped", {seat: name})  with its {holes} filled (a translation may reorder them)
//   T.n("{n} screen", "{n} screens", n)  singular or plural, {n} filled
// scripts/po-update.sh collects these calls from the .qml files (double quotes only).
Singleton {
    id: root

    property var words: ({})
    // the language in use, the system's, and those there are: [[code, name], ...]
    property string lang: "en"
    property string system: "en"
    property var languages: [["en", "English"], ["it", "Italiano"]]

    function load(): void {
        Service.ask("strings", null, a => {
            if (!a.ok)
                return;
            root.lang = a.lang;
            root.system = a.system;
            root.languages = a.languages;
            root.words = a.words || {};
        });
    }

    function tr(s: string): string {
        const w = root.words[s];
        return w && w[0] ? w[0] : s;
    }

    // `s` where a language needs to know more (`ctx`: Italian's genders); the same in English
    function p(ctx: string, s: string): string {
        const w = root.words[ctx + "\u0004" + s];
        return w && w[0] ? w[0] : root.tr(s);
    }

    function fill(s: string, args: var): string {
        let out = s;
        for (const k in args)
            out = out.split("{" + k + "}").join(String(args[k]));
        return out;
    }

    function f(s: string, args: var): string {
        return fill(tr(s), args);
    }

    // both languages here have two forms: one, and the rest
    function n(one: string, many: string, n: int, args: var): string {
        const w = root.words[one + "\u0000" + many];
        const i = n === 1 ? 0 : 1;
        const s = w && w[i] ? w[i] : (n === 1 ? one : many);
        return fill(s, Object.assign({ n: n }, args || {}));
    }

    // a list in words: "a, b e c"
    function list(items: var): string {
        if (items.length < 2)
            return items.join("");
        return root.f("{list} and {last}", { list: items.slice(0, -1).join(", "), last: items[items.length - 1] });
    }
}
