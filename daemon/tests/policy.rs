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
    assert!(r.contains(r#"["bob","hyprseat-greeter"]"#));
    assert!(r.contains("polkit.Result.NO"));
    assert!(r.contains("suspend") && r.contains("inhibit-block-"));
    assert!(hyprseatd::polkit::rules(&[]).contains("var users = [];"));
}
