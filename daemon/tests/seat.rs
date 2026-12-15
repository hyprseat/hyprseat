use hyprseatd::seat::*;

#[test]
fn users_and_names() {
    let root = User::by_name("root").unwrap();
    assert_eq!((root.uid, root.gid), (0, 0));
    assert_eq!(User::name_of(0).as_deref(), Some("root"));
    assert!(User::by_name("no-such-user-hyprseat").is_none());
    assert!(User::by_name("ro\0ot").is_none());

    assert_eq!(seat_id("tv").as_deref(), Some("seat-hyprseat-tv"));
    for bad in ["", "TV", "a/b", "../x", &"x".repeat(33)] {
        assert!(seat_id(bad).is_none(), "{bad}");
    }
    assert!(valid_output("HDMI-A-1") && valid_output("Virtual-2"));
    for bad in ["", "HDMI A", "a\"b", "x\n", &"x".repeat(33)] {
        assert!(!valid_output(bad), "{bad:?}");
    }
}

#[test]
fn a_seats_outputs() {
    let outs = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
    assert!(check_outputs(&outs(&["DP-2"])).is_ok());
    assert!(check_outputs(&outs(&["DP-2", "HDMI-A-1"])).is_ok());
    let names: Vec<String> = (0..MAX_OUTPUTS).map(|i| format!("DP-{i}")).collect();
    assert!(check_outputs(&names).is_ok());
    let err = |v: &[String]| check_outputs(v).unwrap_err();
    assert_eq!(err(&[]), "a seat needs an output");
    assert_eq!(err(&outs(&["DP-2", "DP-3", "DP-2"])), "DP-2 is named twice");
    assert_eq!(
        err(&outs(&["DP-2", "HDMI A"])),
        "bad output name \"HDMI A\""
    );
    let too_many: Vec<String> = (0..=MAX_OUTPUTS).map(|i| format!("DP-{i}")).collect();
    assert!(err(&too_many).contains("at most"));
}
