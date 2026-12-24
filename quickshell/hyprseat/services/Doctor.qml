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
    // what of this session an upgrade replaced while it runs, as `doctor` names it
    readonly property var old: ({
        "your desktop's Hyprland": { label: T.tr("Your desktop’s Hyprland was updated"), text: T.tr("It still runs the old version: sign out, and in again.") },
        "Hyprseat's interface": { label: T.tr("Hyprseat’s interface was updated"), text: T.f("It still runs the old version. Restart it: {cmd}", { cmd: "systemctl --user restart hyprseat-panel" }) },
        "this session's screen lending": { label: T.tr("What lends this session’s screens was updated"), text: T.f("It still runs the old version. Restart it: {cmd}", { cmd: "systemctl --user restart hyprseat-provide" }) }
    })

    // ---- the checks in words, for the System page and the first start ----
    // why the login screen lends nothing, though it is on (`hello`'s login_screen_problem)
    readonly property string notSddm: T.tr("This computer’s display manager is not SDDM, and only SDDM can do this. To use it from the computer’s next start: sudo systemctl enable --force sddm")
    function label(c: var): string {
        const ok = c.status === "ok";
        const users = (c.detail || "").split(",").map(x => x.trim()).filter(x => x);
        switch (c.id) {
        case "service":
            return ok ? T.tr("The service answers") : T.tr("The service does not answer");
        case "guard":
            return ok ? T.tr("Each seat sees only its own screens") : T.tr("A program at a seat could look at the other screens");
        case "service-updated":
            return T.tr("The service was updated");
        case "session-updated":
            return (root.old[c.detail] || {}).label || c.detail;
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
        case "display-manager":
            return T.tr("The login screen does not lend the screens");
        case "pam":
            return ok ? T.tr("PAM sign-ins") : T.tr("PAM sign-ins are missing");
        case "compositor":
            return ok ? T.tr("The seats’ compositor") : T.tr("The seats’ compositor does not start");
        case "kept-off":
            return ok ? T.tr("Limits of the seat users") : T.tr("The limits of the seat users are not in place");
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
            return T.list((c.detail || "").split(/,\s*(?=\d|bt:)/).map(x => {
                const n = /\((.*?)(, off)?\)$/.exec(x.trim());
                return n ? n[1] + (n[2] ? " (" + T.tr("off") + ")" : "") : x.trim();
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
        case "guard":
            return { text: T.f("What keeps each seat to its own screens is off: {detail}. Arch’s kernels can run it. Until it is on, give a seat only to people you trust.", { detail: c.detail || "" }), go: "", page: "" };
        case "provider":
            if (c.detail === "Hyprland")
                return { text: T.tr("This session runs the system’s own Hyprland, which cannot. Sign out, and pick Hyprland (Hyprseat) at the login screen."), go: "", page: "" };
            return { text: T.f("Seats can use your screens once this runs: {cmd}", { cmd: "systemctl --user enable --now hyprseat-provide" }), go: "", page: "" };
        case "seat-users":
            if (c.detail)
                return { text: T.f("The rules name accounts this computer does not have: {who}. Take them away in People, or make the accounts.", { who: c.detail }), go: T.tr("Go to the people"), page: "people" };
            return { text: T.tr("Nobody may sign in on another seat yet: an admin cannot, as they keep the main one. Give someone the User role in People."), go: T.tr("Go to the people"), page: "people" };
        case "greeter":
            return { text: T.tr("Without it, seats start only with a person chosen. Installing Hyprseat again makes it."), go: "", page: "" };
        case "login-screen":
            return { text: T.f("Without it, seats start only with a person chosen. {detail}", { detail: c.detail || "" }), go: T.tr("Settings"), page: "settings" };
        case "display-manager":
            return { text: root.notSddm, go: T.tr("Settings"), page: "settings" };
        case "pam":
            return { text: T.f("Missing: {what}. Installing Hyprseat again puts them back.", { what: c.detail || "" }), go: "", page: "" };
        case "compositor":
            return { text: T.f("The seats and the login screen need it: install, update or rebuild hyprseat-compositor and hyprseat (or the -git ones). {what}", { what: c.detail || "" }), go: "", page: "" };
        case "kept-off":
            return { text: T.f("They could turn the computer off, or change its network or Bluetooth. Missing, changed or not read by the system bus: {what}. The service puts that right when it starts (sudo systemctl restart hyprseatd), or says why it cannot (journalctl -u hyprseatd)", { what: c.detail || "" }), go: "", page: "" };
        case "service":
            return { text: c.detail || T.tr("Start it with: systemctl start hyprseatd"), go: "", page: "" };
        case "service-updated":
            // one of before 1.0 takes the seats down with it
            if ((Service.hello.daemon || "").startsWith("0."))
                return { text: T.f("It still runs the old version, which ends the seats when it stops. When none is on, restart it: {cmd}", { cmd: "sudo systemctl restart hyprseatd" }), go: "", page: "" };
            return { text: T.f("It still runs the old version. Restart it when you like, the seats keep running: {cmd}", { cmd: "sudo systemctl restart hyprseatd" }), go: "", page: "" };
        case "session-updated":
            return { text: (root.old[c.detail] || {}).text || "", go: "", page: "" };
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
