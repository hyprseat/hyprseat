pragma Singleton

import QtQuick
import Quickshell

// `hyprseat doctor --json`, through the bridge: the system's checks and the versions. Run when
// the window opens and on Check again.
Singleton {
    id: root

    property var checks: []
    property var versions: ({})
    property bool running: false
    property real at: 0
    readonly property int problems: checks.filter(c => c.status !== "ok").length

    // ---- the checks in words, for the System page and the first start ----
    function label(c: var): string {
        const ok = c.status === "ok";
        const users = (c.detail || "").split(",").map(x => x.trim()).filter(x => x);
        switch (c.id) {
        case "service":
            return ok ? T.tr("The service answers") : T.tr("The service does not answer");
        case "provider":
            return ok ? T.tr("This session lends its screens") : T.tr("This session does not lend its screens");
        case "policy":
            return ok ? T.tr("Rules read") : T.tr("The rules cannot be read");
        case "admin":
            return ok ? T.f("{name} is an admin", { name: c.detail }) : T.f("{name} is not an admin", { name: c.detail });
        case "seat-users":
            return ok ? T.n("{n} seat user", "{n} seat users", users.length) : users.length ? T.tr("Seat users that do not exist") : T.tr("No seat user");
        case "greeter":
            return ok ? T.tr("Login screen account") : T.tr("No account for the login screen");
        case "login-screen":
            return ok ? T.tr("Login screen") : T.tr("The login screen is missing");
        case "pam":
            return ok ? T.tr("PAM sign-ins") : T.tr("PAM sign-ins are missing");
        case "compositor":
            return ok ? T.tr("The seats’ compositor") : T.tr("The seats’ compositor is missing");
        case "outputs":
            return ok ? T.tr("Screens connected") : T.tr("No screen for one more seat");
        case "free-input":
            return ok ? T.tr("Keyboards and mice free") : T.tr("No free keyboard or mouse");
        case "pieces":
            return ok ? T.tr("Integration with Hyprland") : T.tr("Integration with Hyprland is not in place");
        case "panel":
            return ok ? T.tr("Panel and icon") : c.status === "warn" ? T.tr("The panel and icon do not start by themselves") : T.tr("The panel and icon cannot start");
        }
        return c.id;
    }
    // what an ok check shows on the right
    function shown(c: var): string {
        if (c.id === "admin")
            return "";
        if (c.id === "outputs") {
            const m = /(\d+)\s*\/\s*(\d+)/.exec(c.detail || "");
            if (m)
                return T.f("{n} of {all} outputs", { n: m[1], all: m[2] });
        }
        if (c.id === "pieces") {
            const m = /(\d+) shortcuts, (\d+) rules/.exec(c.detail || "");
            if (m)
                return T.n("{n} shortcut", "{n} shortcuts", Number(m[1])) + ", " + T.n("{n} rule", "{n} rules", Number(m[2]));
        }
        if (c.id === "free-input")
            return T.list((c.detail || "").split(/,\s*(?=\d)/).map(x => {
                const n = /\((.*)\)$/.exec(x.trim());
                return n ? n[1] : x.trim();
            }));
        return c.detail || "";
    }
    // what to do about one that is not right, and where to go
    function advice(c: var): var {
        switch (c.id) {
        case "free-input":
            return { text: T.tr("For another seat plug in a USB keyboard and mouse, or move them from a seat that does not use them."), go: T.tr("Go to the devices"), page: "devices" };
        case "outputs":
            return { text: T.tr("A seat needs a screen more than your desktop keeps: plug one in, or lend one of yours."), go: T.tr("Go to the screens"), page: "screens" };
        case "provider":
            return { text: T.tr("Add exec-once = hyprseat provide to your Hyprland configuration and sign in again: seats can then use your screens."), go: "", page: "" };
        case "seat-users":
            if (c.detail)
                return { text: T.f("The rules name accounts this computer does not have: {who}. Take them away in People, or make the accounts.", { who: c.detail }), go: T.tr("Go to the people"), page: "people" };
            return { text: T.tr("Nobody may sign in on another seat yet: an admin cannot, as they keep the main one. Give someone the User role in People."), go: T.tr("Go to the people"), page: "people" };
        case "greeter":
            return { text: T.tr("Without it, seats start only with a person chosen. Installing Hyprseat again makes it."), go: "", page: "" };
        case "login-screen":
            return { text: T.f("Without it, seats start only with a person chosen. {detail}", { detail: c.detail || "" }), go: T.tr("Settings"), page: "settings" };
        case "pam":
            return { text: T.f("Missing: {what}. Installing Hyprseat again puts them back.", { what: c.detail || "" }), go: "", page: "" };
        case "service":
            return { text: c.detail || T.tr("Start it with: systemctl start hyprseatd"), go: "", page: "" };
        case "pieces":
            return c.detail ? { text: T.tr("A shortcut of Hyprseat’s is taken by another bind: change it in Settings."), go: T.tr("Settings"), page: "settings" } : { text: T.tr("Hyprseat’s interface is not running: its window rule, the panel’s blur and the shortcuts are there only while it runs."), go: "", page: "" };
        case "panel":
            if (c.detail === "quickshell")
                return { text: T.tr("Quickshell is missing: the panel and the window need it (package quickshell)."), go: "", page: "" };
            if (c.status === "fail")
                return { text: T.tr("Hyprseat’s interface is not installed: installing Hyprseat again puts it back."), go: "", page: "" };
            return { text: T.tr("They start only by hand. Turn on “Icon and panel at sign-in” in Settings."), go: T.tr("Settings"), page: "settings" };
        }
        return { text: c.detail || "", go: "", page: "" };
    }
    function version(v: var): string {
        if (!v)
            return "—";
        if (typeof v === "string")
            return v;
        return v.patches ? T.n("{v} + {n} patch", "{v} + {n} patches", v.patches).replace("{v}", v.release) : v.release || "—";
    }

    function run(): void {
        root.running = true;
        Service.ask("doctor", null, a => {
            root.running = false;
            if (!a.ok)
                return;
            root.checks = a.doctor.checks || [];
            root.versions = a.doctor.versions || {};
            root.at = Date.now();
        });
    }

    Connections {
        target: Service

        function onUpChanged(): void {
            if (Service.up)
                root.run();
        }
    }
}
