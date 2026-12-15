use hyprseatd::api::*;

fn parse(s: &str) -> Result<Request, serde_json::Error> {
    serde_json::from_str(s)
}

#[test]
fn requests_round_trip_and_strangers_are_refused() {
    let r = Request {
        v: 1,
        op: Op::Start {
            seat: "a".into(),
            user: Some("u".into()),
            outputs: vec!["HDMI-A-1".into(), "DP-2".into()],
            devices: vec!["3-7:1532:0098".into()],
        },
    };
    let json = serde_json::to_string(&r).unwrap();
    assert_eq!(parse(&json).unwrap(), r);
    assert_eq!(parse(r#"{"v":1,"op":"status"}"#).unwrap().op, Op::Status);
    // no user: a login screen
    let r = parse(r#"{"v":1,"op":"start","seat":"a","outputs":["DP-1"],"devices":["x"]}"#).unwrap();
    assert!(matches!(r.op, Op::Start { user: None, .. }));
    assert!(parse(r#"{"v":1,"op":"status","extra":1}"#).is_err());
    assert!(parse(r#"{"v":1,"op":"reboot"}"#).is_err());
    assert!(parse(r#"{"v":1,"op":"stop"}"#).is_err());
    assert!(parse(r#"{"op":"status"}"#).is_err());
}

#[test]
fn responses_carry_only_what_they_have() {
    assert_eq!(
        serde_json::to_string(&Response::ok()).unwrap(),
        r#"{"ok":true}"#
    );
    assert_eq!(
        serde_json::to_string(&Response::err(ErrorKind::Refused, "no")).unwrap(),
        r#"{"ok":false,"error":{"kind":"refused","message":"no"}}"#
    );
}

#[test]
fn providers_are_asked_in_their_own_message() {
    assert_eq!(parse(r#"{"v":1,"op":"provide"}"#).unwrap().op, Op::Provide);
    assert!(parse(r#"{"v":1,"op":"provide","seat":"x"}"#).is_err());
    let req = ProviderRequest {
        lease: vec!["HDMI-A-1".into(), "DP-2".into()],
        seat: "tv".into(),
    };
    let json = serde_json::to_string(&req).unwrap();
    assert_eq!(json, r#"{"lease":["HDMI-A-1","DP-2"],"seat":"tv"}"#);
    assert_eq!(serde_json::from_str::<ProviderRequest>(&json).unwrap(), req);
    assert!(
        serde_json::from_str::<ProviderRequest>(r#"{"lease":["x"],"seat":"y","z":1}"#).is_err()
    );
}
