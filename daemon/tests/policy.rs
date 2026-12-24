use hyprseatd::policy::Policy;
use std::path::Path;

#[test]
fn parses_users_and_ports() {
    let p = Policy::parse(
        "# comment\nprimary = alice\n\nsecondary=bob\nallow-port = 5-1\nsecondary = guest_2\n",
    )
    .unwrap();
    assert_eq!(p.admins, ["alice"]);
    assert_eq!(p.users, ["bob", "guest_2"]);
    assert_eq!(p.allow_ports, ["5-1"]);
    assert_eq!(p.greeter, None);
    assert_eq!(Policy::parse("").unwrap(), Policy::default());
    let p = Policy::parse("greeter = hyprseat-greeter").unwrap();
    assert_eq!(p.greeter.as_deref(), Some("hyprseat-greeter"));
    // the computer's own login screen lends screens; it reads back as written, and is edited
    // like the other roles
    let q = Policy::parse("admin = alice\n")
        .unwrap()
        .edited(hyprseatd::policy::Role::Lender, "sddm", true)
        .unwrap();
    assert_eq!(q.lenders, ["sddm"]);
    assert!(
        q.edited(hyprseatd::policy::Role::Lender, "alice", true)
            .is_err(),
        "an admin is no lender"
    );
    let p = Policy::parse("admin = alice\nlender = sddm\n").unwrap();
    assert_eq!(p.lenders, ["sddm"]);
    assert_eq!(Policy::parse(&p.render()).unwrap(), p);
}

#[test]
fn refuses_what_it_does_not_understand() {
    for bad in [
        "primary alice",
        "primry = alice",
        "primary = Alice",
        "primary = -x",
        "secondary = a b",
        "secondary = root",
        "primary = alice\nsecondary = alice",
        "secondary = ../x",
        "greeter = root",
        "greeter = g\ngreeter = h",
        "primary = alice\ngreeter = alice",
        "secondary = b\ngreeter = b",
        // a lender lends, nothing else
        "lender = root",
        "admin = alice\nlender = alice",
        "user = b\nlender = b",
        "greeter = g\nlender = g",
    ] {
        assert!(Policy::parse(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn refuses_a_file_root_does_not_own() {
    // in a test, the file is ours, not root's
    let dir = std::env::temp_dir().join(format!("hyprseat-policy-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("policy.conf");
    std::fs::write(&f, "primary = alice\n").unwrap();
    let r = Policy::load(&f);
    std::fs::remove_dir_all(&dir).unwrap();
    if unsafe { libc_geteuid() } != 0 {
        assert!(r.is_err());
    }
    assert!(Policy::load(Path::new("/nonexistent/policy.conf")).is_err());
}

extern "C" {
    #[link_name = "geteuid"]
    fn libc_geteuid() -> u32;
}

#[test]
fn admin_and_user_are_todays_names() {
    let p = Policy::parse("admin = alice\nuser = bob\ngreeter = g\nallow-port = 5-1\n").unwrap();
    assert_eq!(p.admins, ["alice"]);
    assert_eq!(p.users, ["bob"]);
    // what the daemon writes reads back the same, with the old names gone
    assert_eq!(Policy::parse(&p.render()).unwrap(), p);
    let old = Policy::parse("primary = alice\nsecondary = bob\ngreeter = g\nallow-port = 5-1\n");
    assert_eq!(old.unwrap(), p);
    assert!(!p.render().contains("primary"));
}

#[test]
fn edits_are_checked_like_the_file() {
    use hyprseatd::policy::Role;
    let p = Policy::parse("admin = alice\nuser = a\n").unwrap();
    let q = p.edited(Role::User, "b", true).unwrap();
    assert_eq!(q.users, ["a", "b"]);
    assert_eq!(q.edited(Role::User, "b", true).unwrap(), q, "adding twice");
    assert_eq!(q.edited(Role::User, "a", false).unwrap().users, ["b"]);
    assert_eq!(
        p.edited(Role::Greeter, "g", true)
            .unwrap()
            .greeter
            .as_deref(),
        Some("g")
    );
    for (role, name) in [
        (Role::Admin, "a"),    // both admin and user
        (Role::User, "alice"), // idem
        (Role::User, "root"),
        (Role::Greeter, "a"), // the greeter has no other role
        (Role::User, "A b"),
    ] {
        assert!(p.edited(role, name, true).is_err(), "{role:?} {name}");
    }
    assert!(
        p.edited(Role::Admin, "alice", false).is_err(),
        "no admin left"
    );
}

#[test]
fn saving_replaces_the_file() {
    let dir = std::env::temp_dir().join(format!("hyprseat-policy-save-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("policy.conf");
    std::fs::write(&f, "primary = alice\n").unwrap();
    let p = Policy::parse("admin = alice\nuser = a\n").unwrap();
    p.save(&f).unwrap();
    assert_eq!(
        Policy::parse(&std::fs::read_to_string(&f).unwrap()).unwrap(),
        p
    );
    assert!(!dir.join("policy.conf.new").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_polkit_rule_names_seat_users_only() {
    let r = hyprseatd::polkit::rules(&["bob".into(), "hyprseat-greeter".into()]);
    // what pacman's pre_remove looks for before removing it
    assert!(r.starts_with("// Written by hyprseatd from /etc/hyprseat/policy.conf"));
    assert!(r.contains(r#"var users = ["bob","hyprseat-greeter"];"#));
    assert!(r.contains(
        "if (users.indexOf(subject.user) < 0)\n        return polkit.Result.NOT_HANDLED;"
    ));
    assert!(r.contains("if (any(never))\n        return polkit.Result.NO;"));
    assert!(r.contains("if (any(admin))\n        return polkit.Result.AUTH_ADMIN;"));
    // the lists are the ones the tests below check, as JSON
    let json = |l: &[&str]| serde_json::to_string(l).unwrap();
    assert!(r.contains(&format!("var never = {};", json(hyprseatd::polkit::NEVER))));
    assert!(r.contains(&format!("var admin = {};", json(hyprseatd::polkit::ADMIN))));
    assert!(r.contains("if (any(seat))\n        return polkit.Result.YES;"));
    assert!(r.contains(&format!("var seat = {};", json(hyprseatd::polkit::SEAT))));
    assert_eq!(r.matches('{').count(), r.matches('}').count());
    assert_eq!(r.matches('(').count(), r.matches(')').count());
    assert!(hyprseatd::polkit::rules(&[]).contains("var users = [];"));
}

/// What the rule answers a seat user, as its JavaScript decides: by prefix, `never` first.
fn answers(action: &str) -> &'static str {
    let any = |l: &[&str]| l.iter().any(|p| action.starts_with(p));
    if any(hyprseatd::polkit::NEVER) {
        "no"
    } else if any(hyprseatd::polkit::ADMIN) {
        "admin"
    } else if any(hyprseatd::polkit::SEAT) {
        "yes"
    } else {
        "polkit's"
    }
}

#[test]
fn seat_users_never_stop_the_computer_nor_switch_its_consoles() {
    for a in [
        "power-off",
        "power-off-multiple-sessions",
        "power-off-ignore-inhibit",
        "reboot",
        "reboot-multiple-sessions",
        "halt",
        "suspend",
        "suspend-ignore-inhibit",
        "suspend-then-hibernate",
        "hibernate-multiple-sessions",
        "hybrid-sleep",
        "inhibit-block-sleep",
        "inhibit-block-shutdown",
        "inhibit-handle-power-key",
        "inhibit-handle-suspend-key",
        "inhibit-handle-hibernate-key",
        "inhibit-handle-reboot-key",
        "inhibit-handle-lid-switch",
        "set-reboot-parameter",
        "set-reboot-to-firmware-setup",
        "set-reboot-to-boot-loader-menu",
        "set-reboot-to-boot-loader-entry",
        "chvt",
    ] {
        assert_eq!(answers(&format!("org.freedesktop.login1.{a}")), "no", "{a}");
    }
}

#[test]
fn what_changes_the_computer_for_everyone_needs_an_admin() {
    for a in [
        "org.freedesktop.NetworkManager.network-control",
        "org.freedesktop.NetworkManager.enable-disable-network",
        "org.freedesktop.NetworkManager.enable-disable-wifi",
        "org.freedesktop.NetworkManager.wifi.share.open",
        "org.freedesktop.NetworkManager.settings.modify.own",
        "org.freedesktop.network1.set-dns-servers",
        "org.freedesktop.resolve1.set-dns-servers",
        "org.freedesktop.ModemManager1.Messaging",
        "org.freedesktop.udisks2.filesystem-mount",
        "org.freedesktop.udisks2.encrypted-unlock",
        "org.freedesktop.udisks2.modify-device",
        "org.freedesktop.udisks2.power-off-drive",
        "org.freedesktop.packagekit.package-install",
        "org.freedesktop.Flatpak.app-install",
        "org.freedesktop.fwupd.update-hotplug",
        "org.freedesktop.sysupdate1.update",
        "org.freedesktop.UPower.enable-charging-limit",
        "org.freedesktop.UPower.PowerProfiles.switch-profile",
        "net.hadess.PowerProfiles.switch-profile",
        "net.hadess.PowerProfiles.hold-profile",
        "com.redhat.tuned.switch_profile",
        "com.redhat.tuned.auto_profile",
        "org.freedesktop.timedate1.set-timezone",
        "org.freedesktop.hostname1.set-static-hostname",
        "org.freedesktop.locale1.set-keyboard",
        "org.freedesktop.bolt.enroll",
        "org.freedesktop.color-manager.modify-device",
        "org.debian.pcsc-lite.access_card",
        "org.freedesktop.login1.set-self-linger",
    ] {
        assert_eq!(answers(a), "admin", "{a}");
    }
}

#[test]
fn sound_at_a_seat_is_as_quick_as_at_the_computers_own_screen() {
    // polkit gives it to local sessions only, and a seat's is not one
    for a in ["acquire-real-time", "acquire-high-priority"] {
        let a = format!("org.freedesktop.RealtimeKit1.{a}");
        assert_eq!(answers(&a), "yes", "{a}");
    }
    assert_eq!(answers("org.freedesktop.RealtimeKit"), "polkit's");
}

#[test]
fn what_a_seat_needs_is_left_to_polkit() {
    for a in [
        // lockers before sleep, players, the user's own records and namespaces
        "org.freedesktop.login1.inhibit-delay-sleep",
        "org.freedesktop.login1.inhibit-delay-shutdown",
        "org.freedesktop.login1.inhibit-block-idle",
        "org.freedesktop.login1.lock-sessions",
        "org.freedesktop.accounts.change-own-user-data",
        "org.freedesktop.home1.update-home-by-owner",
        "io.systemd.namespace-resource.allocate-user-namespace",
        "com.redhat.tuned.active_profile",
        "org.opensuse.cupspkhelper.mechanism.job-edit",
        "org.freedesktop.policykit.exec",
    ] {
        assert_eq!(answers(a), "polkit's", "{a}");
    }
}

#[test]
fn the_bus_policy_keeps_seat_users_off_bluez() {
    let p = hyprseatd::dbus::policy(&["bob".into(), "hyprseat-greeter".into()]);
    // what pacman's pre_remove looks for before removing it
    assert!(p.starts_with("<!-- Written by hyprseatd from /etc/hyprseat/policy.conf"));
    assert!(p.contains("<!DOCTYPE busconfig PUBLIC"));
    assert!(p.ends_with("</busconfig>\n"));
    for u in ["bob", "hyprseat-greeter"] {
        let at = p.find(&format!("<policy user=\"{u}\">")).expect(u);
        let section = &p[at..at + p[at..].find("</policy>").unwrap()];
        for name in ["org.bluez", "org.bluez.mesh"] {
            assert!(
                section.contains(&format!("<deny send_destination=\"{name}\"/>")),
                "{u} {name}"
            );
            assert!(
                section.contains(&format!("<deny receive_sender=\"{name}\"/>")),
                "{u} {name}"
            );
        }
    }
    assert_eq!(p.matches("<policy ").count(), 2);
    assert_eq!(p.matches("</policy>").count(), 2);
    // nothing allowed, nobody else touched
    assert!(!p.contains("<allow") && !p.contains("context=") && !p.contains("group="));
    // still a file the bus reads, with nobody in it
    assert!(hyprseatd::dbus::policy(&[]).ends_with("<busconfig>\n</busconfig>\n"));
    // and a name never closes its attribute
    let odd = hyprseatd::dbus::policy(&["a\"b<c>&'".into()]);
    assert!(odd.contains(r#"<policy user="a&quot;b&lt;c&gt;&amp;&apos;">"#));
}

#[test]
fn the_bus_policy_is_written_when_it_changes() {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("hyprseat-bus-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let f = dir.join("hyprseat.conf");
    let users = vec!["bob".to_string()];
    assert!(hyprseatd::dbus::write(&f, &users).unwrap());
    assert!(
        !hyprseatd::dbus::write(&f, &users).unwrap(),
        "rewritten unchanged"
    );
    assert!(hyprseatd::dbus::write(&f, &[]).unwrap());
    assert_eq!(
        std::fs::read_to_string(&f).unwrap(),
        hyprseatd::dbus::policy(&[])
    );
    // readable by everyone, as the bus's other files are
    let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode & 0o644, 0o644);
    assert!(!dir.join("hyprseat.conf.new").exists());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_bus_policy_makes_its_directory() {
    use std::os::unix::fs::PermissionsExt;
    // Arch's dbus brings no /etc/dbus-1/system.d: only a few other packages do
    let dir = std::env::temp_dir().join(format!("hyprseat-bus-dir-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let f = dir.join("dbus-1/system.d/hyprseat.conf");
    let users = vec!["bob".to_string()];
    assert!(!hyprseatd::dbus::in_place(&f, &users));
    assert!(hyprseatd::dbus::write(&f, &users).unwrap());
    assert!(hyprseatd::dbus::in_place(&f, &users));
    // the bus, which is not root, reads it
    let mode = std::fs::metadata(f.parent().unwrap())
        .unwrap()
        .permissions()
        .mode();
    assert_eq!(mode & 0o005, 0o005, "{mode:o}");
    // a policy for other users, or a file someone changed, is not in place
    assert!(!hyprseatd::dbus::in_place(&f, &[]));
    std::fs::write(&f, "<busconfig/>\n").unwrap();
    assert!(!hyprseatd::dbus::in_place(&f, &users));
    std::fs::remove_dir_all(&dir).unwrap();
}
