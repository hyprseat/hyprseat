use hyprseatd::sddm::*;

#[test]
fn a_login_comes_through_whole_and_only_when_complete() {
    let mut buf = 0u32.to_be_bytes().to_vec(); // Connect
    buf.extend(encode_login("bob", "pà€ss", (1, "hyprland.desktop")));
    let (msg, n) = parse(&buf).unwrap().unwrap();
    assert_eq!((msg, n), (GreeterMessage::Connect, 4));
    let rest = &buf[n..];
    for cut in 0..rest.len() {
        assert_eq!(parse(&rest[..cut]), Ok(None), "cut at {cut}");
    }
    let (msg, n) = parse(rest).unwrap().unwrap();
    assert_eq!(n, rest.len());
    match msg {
        GreeterMessage::Login {
            user,
            password,
            session,
        } => {
            assert_eq!(user, "bob");
            assert_eq!(password.as_bytes(), "pà€ss".as_bytes());
            assert_eq!(session, (1, "hyprland.desktop".to_string()));
            assert_eq!(format!("{password:?}"), "Secret(8 bytes)");
        }
        m => panic!("{m:?}"),
    }
}

#[test]
fn strangers_are_invalid_and_power_is_just_a_request() {
    assert!(parse(&7u32.to_be_bytes()).is_err());
    assert_eq!(
        parse(&2u32.to_be_bytes()).unwrap().unwrap().0,
        GreeterMessage::Power(2)
    );
    // a huge or odd string length
    let mut bad = 1u32.to_be_bytes().to_vec();
    bad.extend(1_000_000u32.to_be_bytes());
    assert!(parse(&bad).is_err());
    let mut odd = 1u32.to_be_bytes().to_vec();
    odd.extend(3u32.to_be_bytes());
    assert!(parse(&odd).is_err());
    // a null string is an empty one
    let mut null = 1u32.to_be_bytes().to_vec();
    null.extend(u32::MAX.to_be_bytes()); // user
    null.extend(u32::MAX.to_be_bytes()); // password
    null.extend(0u32.to_be_bytes());
    null.extend(u32::MAX.to_be_bytes());
    match parse(&null).unwrap().unwrap().0 {
        GreeterMessage::Login { user, password, .. } => {
            assert!(user.is_empty() && password.is_empty())
        }
        m => panic!("{m:?}"),
    }
}

#[test]
fn replies_are_what_the_greeter_reads() {
    assert_eq!(
        DaemonMessage::HostName("ab".into()).encode(),
        [0, 0, 0, 0, 0, 0, 0, 4, 0, b'a', 0, b'b']
    );
    assert_eq!(
        DaemonMessage::Capabilities(0).encode(),
        [0, 0, 0, 1, 0, 0, 0, 0]
    );
    assert_eq!(DaemonMessage::LoginSucceeded.encode(), [0, 0, 0, 2]);
    assert_eq!(DaemonMessage::LoginFailed.encode(), [0, 0, 0, 3]);
    assert_eq!(
        DaemonMessage::InformationMessage("x".into()).encode(),
        [0, 0, 0, 4, 0, 0, 0, 2, 0, b'x']
    );
}
