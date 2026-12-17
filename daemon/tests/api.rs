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

#[test]
fn m7_ops() {
    // an admin ejects someone else's door and waits for their files
    let r = parse(r#"{"v":1,"op":"eject","device":"4-4","user":"giulia","wait":true}"#).unwrap();
    assert!(
        matches!(r.op, Op::Eject { ref user, wait: true, force: false, .. } if user.as_deref() == Some("giulia"))
    );
    // a stop with a minute to save
    assert_eq!(
        parse(r#"{"v":1,"op":"stop","seat":"tv","grace":60}"#)
            .unwrap()
            .op,
        Op::Stop {
            seat: "tv".into(),
            grace: Some(60)
        }
    );
    assert_eq!(
        serde_json::to_string(&parse(r#"{"v":1,"op":"stop","seat":"tv"}"#).unwrap()).unwrap(),
        r#"{"v":1,"op":"stop","seat":"tv"}"#
    );
    assert!(matches!(
        parse(r#"{"v":1,"op":"identify","held":true}"#).unwrap().op,
        Op::Identify { held: true, .. }
    ));
    assert_eq!(parse(r#"{"v":1,"op":"notices"}"#).unwrap().op, Op::Notices);
    assert!(parse(r#"{"v":1,"op":"notices","all":true}"#).is_err());
    // what the daemon says: only the fields of the kind
    let n = Notice {
        id: 3,
        kind: "stopping".into(),
        at: 100,
        seat: Some("tv".into()),
        by: Some("admin".into()),
        until: Some(160),
        ..Notice::default()
    };
    assert_eq!(
        serde_json::to_string(&n).unwrap(),
        r#"{"id":3,"kind":"stopping","at":100,"seat":"tv","by":"admin","until":160}"#
    );
}

#[test]
fn layout_ops() {
    // read, keep a place, forget one
    assert!(matches!(
        parse(r#"{"v":1,"op":"layout","seat":"studio"}"#)
            .unwrap()
            .op,
        Op::Layout {
            output: None,
            place: None,
            forget: false,
            ..
        }
    ));
    let r = parse(
        r#"{"v":1,"op":"layout","seat":"studio","output":"DP-2","place":{"position":"0x0","transform":1}}"#,
    )
    .unwrap();
    let Op::Layout { place: Some(p), .. } = &r.op else {
        panic!("{r:?}")
    };
    assert_eq!(p.position.as_deref(), Some("0x0"));
    assert_eq!((p.mode.as_deref(), p.transform), (None, Some(1)));
    assert_eq!(
        serde_json::to_string(&r).unwrap(),
        r#"{"v":1,"op":"layout","seat":"studio","output":"DP-2","place":{"position":"0x0","transform":1}}"#
    );
    assert!(matches!(
        parse(r#"{"v":1,"op":"layout","seat":"studio","output":"DP-2","forget":true}"#)
            .unwrap()
            .op,
        Op::Layout { forget: true, .. }
    ));
    // a place says only what it knows
    assert!(parse(
        r#"{"v":1,"op":"layout","seat":"studio","output":"DP-2","place":{"rotate":90}}"#
    )
    .is_err());
}

#[test]
fn m5_ops() {
    // watch is a stream of its own, like provide
    assert_eq!(parse(r#"{"v":1,"op":"watch"}"#).unwrap().op, Op::Watch);
    assert!(parse(r#"{"v":1,"op":"watch","seats":true}"#).is_err());
    assert_eq!(parse(r#"{"v":1,"op":"outputs"}"#).unwrap().op, Op::Outputs);
    // force is optional, and left out when false
    let r = parse(r#"{"v":1,"op":"eject","device":"4-4"}"#).unwrap();
    assert_eq!(
        r.op,
        Op::Eject {
            device: "4-4".into(),
            force: false,
            user: None,
            wait: false,
        }
    );
    assert_eq!(
        serde_json::to_string(&r).unwrap(),
        r#"{"v":1,"op":"eject","device":"4-4"}"#
    );
    assert!(matches!(
        parse(r#"{"v":1,"op":"eject","device":"4-4","force":true}"#)
            .unwrap()
            .op,
        Op::Eject { force: true, .. }
    ));
    assert!(parse(r#"{"v":1,"op":"mount","device":"4-4"}"#).is_ok());
    assert!(matches!(
        parse(r#"{"v":1,"op":"identify"}"#).unwrap().op,
        Op::Identify { seconds: None, ref exclude, held: false } if exclude.is_empty()
    ));
    assert!(
        parse(r#"{"v":1,"op":"setup-save","name":"Evening","seats":["tv"],"starts":"login"}"#)
            .is_ok()
    );
    assert!(parse(r#"{"v":1,"op":"setup-apply","name":"Evening"}"#).is_ok());
    assert!(parse(r#"{"v":1,"op":"setup-apply"}"#).is_err());
    assert_eq!(
        parse(r#"{"v":1,"op":"show","output":"HDMI-A-1"}"#)
            .unwrap()
            .op,
        Op::Show {
            output: "HDMI-A-1".into(),
            seconds: None
        }
    );
    assert!(parse(r#"{"v":1,"op":"show"}"#).is_err());
    // an event is one field
    let e: Event = serde_json::from_str(r#"{"event":"seats"}"#).unwrap();
    assert!(EVENTS.contains(&e.event.as_str()));
    assert!(serde_json::from_str::<Event>(r#"{"event":"seats","x":1}"#).is_err());
}
