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
