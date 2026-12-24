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
    // a newer daemon's field: the provider goes on without it
    assert_eq!(
        serde_json::from_str::<ProviderRequest>(r#"{"lease":["x"],"seat":"y","z":1}"#).unwrap(),
        ProviderRequest {
            lease: vec!["x".into()],
            seat: "y".into()
        }
    );
}

#[test]
fn api_v1_only_grows() {
    // what the daemon sends is read leniently: a newer daemon may add fields
    assert_eq!(
        serde_json::from_str::<Event>(r#"{"event":"seats","since":3}"#).unwrap(),
        Event {
            event: "seats".into()
        }
    );
    let r: Response = serde_json::from_str(r#"{"ok":true,"version":1,"later":[1,2]}"#).unwrap();
    assert_eq!(r.version, Some(1));
    // what it is asked is read strictly: an older daemon says what it does not know
    assert!(parse(r#"{"v":1,"op":"status","later":true}"#).is_err());
    assert!(parse(r#"{"v":2,"op":"status"}"#).is_ok_and(|r| r.v == 2));
    // a paired Bluetooth keyboard that is off came later, with no field it needs: whoever knew
    // devices that are not plugged in reads it as one, nobody's
    let off = r#"{"id":"bt:02:00:00:5e:00:03","name":"Test Keyboard","removable":"removable","selectable":true,"hub":false,"seat":null,"shared":[],"kinds":["keyboard"],"present":false}"#;
    let d: Device = serde_json::from_str(off).unwrap();
    assert!(!d.present && !d.unpaired && d.selectable && d.seat.is_none());
    assert_eq!(serde_json::to_string(&d).unwrap(), off);
    // a seat's that is paired no more says so, in a field only it has
    let gone = Device {
        seat: Some("tv".into()),
        unpaired: true,
        ..d
    };
    assert_eq!(
        serde_json::to_string(&gone).unwrap(),
        off.replace("null", "\"tv\"")
            .replace("false}", "false,\"unpaired\":true}")
    );
    // and a device of a daemon from before `present` is plugged in
    let d: Device = serde_json::from_str(
        r#"{"id":"3-7:1532:0098","name":"","removable":"removable","selectable":true,"seat":null}"#,
    )
    .unwrap();
    assert!(d.present);
    assert_eq!(VERSION, 1);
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
    // a device given while it is off: not there yet
    let n = Notice {
        id: 4,
        kind: "device-added".into(),
        at: 100,
        seat: Some("tv".into()),
        name: "Test Keyboard".into(),
        present: Some(false),
        ..Notice::default()
    };
    assert_eq!(
        serde_json::to_string(&n).unwrap(),
        r#"{"id":4,"kind":"device-added","at":100,"seat":"tv","name":"Test Keyboard","present":false}"#
    );
}

#[test]
fn drives_and_the_disk_seen_in_them() {
    // which stick is meant is optional: scripts name it by its port and model alone
    let asked = r#"{"v":1,"op":"format","device":"3-2:0951:1666"}"#;
    let r = parse(asked).unwrap();
    assert!(matches!(r.op, Op::Format { disk: None, .. }));
    assert_eq!(serde_json::to_string(&r).unwrap(), asked);
    let asked = r#"{"v":1,"op":"format","device":"3-2:0951:1666","fs":"vfat","disk":57}"#;
    let r = parse(asked).unwrap();
    assert!(matches!(r.op, Op::Format { disk: Some(57), .. }));
    assert_eq!(serde_json::to_string(&r).unwrap(), asked);
    // what `devices` says of a drive, and what it says of the rest as before
    let mouse = r#"{"id":"3-1:1532:0098","name":"Mouse","removable":"removable","selectable":true,"hub":false,"seat":null,"shared":[],"kinds":["pointer"],"present":true}"#;
    let mouse: Device = serde_json::from_str(mouse).unwrap();
    assert_eq!((mouse.claim.as_ref(), mouse.disks.len()), (None, 0));
    let drive = Device {
        id: "3-2.1:0951:1666".into(),
        seat: Some("tv".into()),
        claim: Some("3-2:05e3:0610".into()),
        disks: vec![Disk {
            seq: 57,
            size: 32_000_000_000,
        }],
        ..mouse.clone()
    };
    let says = serde_json::to_string(&drive).unwrap();
    assert!(
        says.ends_with(
            r#""present":true,"claim":"3-2:05e3:0610","disks":[{"seq":57,"size":32000000000}]}"#
        ),
        "{says}"
    );
    let says = serde_json::to_string(&mouse).unwrap();
    assert!(!says.contains("claim") && !says.contains("disks"), "{says}");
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
    // what an older client sends still holds; the grace and the plan are optional
    for (text, grace, plan) in [
        (
            r#"{"v":1,"op":"setup-apply","name":"Evening"}"#,
            None,
            false,
        ),
        (
            r#"{"v":1,"op":"setup-apply","name":"Evening","grace":20}"#,
            Some(20),
            false,
        ),
        (
            r#"{"v":1,"op":"setup-apply","name":"Evening","plan":true}"#,
            None,
            true,
        ),
    ] {
        let r = parse(text).unwrap();
        let name = "Evening".to_string();
        assert_eq!(r.op, Op::SetupApply { name, grace, plan }, "{text}");
        assert_eq!(serde_json::to_string(&r).unwrap(), text);
    }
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
    // an event is one field (a newer daemon's others are left: api_v1_only_grows)
    let e: Event = serde_json::from_str(r#"{"event":"seats"}"#).unwrap();
    assert!(EVENTS.contains(&e.event.as_str()));
}

/// The same garbage every run, without a dependency: xorshift64*.
struct Garbage(u64);

impl Garbage {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn bytes(&mut self, n: usize) -> Vec<u8> {
        (0..n).map(|_| self.next() as u8).collect()
    }
}

fn refused_as_malformed(r: Result<Request, ApiError>, what: &[u8]) {
    let e = r.expect_err(&String::from_utf8_lossy(what));
    assert_eq!(
        e.kind,
        ErrorKind::Protocol,
        "{}",
        String::from_utf8_lossy(what)
    );
}

#[test]
fn hostile_requests_are_protocol_errors() {
    let ops = [
        Op::Hello,
        Op::Status,
        Op::Devices,
        Op::Outputs,
        Op::Policy,
        Op::Watch,
        Op::Provide,
        Op::Start {
            seat: "a".into(),
            user: Some("u".into()),
            outputs: vec!["HDMI-A-1".into()],
            devices: vec!["3-7:1532:0098".into()],
        },
    ];
    let seeds: Vec<Vec<u8>> = ops
        .into_iter()
        .map(|op| serde_json::to_vec(&Request { v: VERSION, op }).unwrap())
        .collect();
    let tokens: &[&[u8]] = &[
        b"{",
        b"}",
        b"[",
        b"]",
        b",",
        b":",
        b"\"v\"",
        b"\"op\"",
        b"\"start\"",
        b"\"seat\"",
        b"1",
        b"-1",
        b"4294967296",
        b"1e999",
        b"null",
        b"true",
        b"\"\\ud800\"",
        b"\"\\u0000\"",
        b"\xff",
        b" ",
        b"\"",
    ];
    let mut g = Garbage(0x5eed_f00d_ba55);
    for round in 0..20_000 {
        let data = match round % 4 {
            // noise
            0 => {
                let n = g.below(300);
                g.bytes(n)
            }
            // a request with a few bytes flipped, dropped or added
            1 => {
                let mut d = seeds[g.below(seeds.len())].clone();
                for _ in 0..1 + g.below(6) {
                    let at = g.below(d.len() + 1);
                    match g.below(3) {
                        0 if at < d.len() => d[at] = g.next() as u8,
                        1 if at < d.len() => {
                            d.remove(at);
                        }
                        _ => d.insert(at, g.next() as u8),
                    }
                }
                d
            }
            // a request cut short
            2 => {
                let d = &seeds[g.below(seeds.len())];
                d[..g.below(d.len())].to_vec()
            }
            // JSON's own pieces, in any order
            _ => (0..g.below(40))
                .flat_map(|_| tokens[g.below(tokens.len())].to_vec())
                .collect(),
        };
        match request(&data, false) {
            // garbling can make another valid request: then it is one, whole
            Ok(r) => {
                assert_eq!(r.v, VERSION);
                let again = serde_json::to_vec(&r).unwrap();
                assert_eq!(request(&again, false).unwrap(), r);
            }
            Err(_) => refused_as_malformed(request(&data, false), &data),
        }
    }
}

#[test]
fn deep_huge_and_odd_requests_are_protocol_errors() {
    let deep = "[".repeat(100_000);
    let deep_field = format!(
        r#"{{"v":1,"op":"start","seat":{}1{},"outputs":[],"devices":[]}}"#,
        r#"{"a":"#.repeat(5_000),
        "}".repeat(5_000)
    );
    let cases: Vec<Vec<u8>> = [
        "",
        " ",
        "null",
        "[]",
        "\"status\"",
        "{}",
        r#"{"v":1}"#,
        r#"{"op":"status"}"#,
        r#"{"v":0,"op":"status"}"#,
        r#"{"v":2,"op":"status"}"#,
        r#"{"v":-1,"op":"status"}"#,
        r#"{"v":4294967296,"op":"status"}"#,
        r#"{"v":1e999,"op":"status"}"#,
        r#"{"v":"1","op":"status"}"#,
        r#"{"v":1,"op":"status","v":2}"#,
        r#"{"v":1,"op":"status","extra":null}"#,
        r#"{"v":1,"op":"STATUS"}"#,
        r#"{"v":1,"op":"start","seat":1,"outputs":[],"devices":[]}"#,
        r#"{"v":1,"op":"start","seat":"a","outputs":"DP-1","devices":[]}"#,
        r#"{"v":1,"op":"status"} {"v":1,"op":"status"}"#,
        r#"{"v":1,"op":"status"}x"#,
        "\u{feff}{\"v\":1,\"op\":\"status\"}",
        "{\"v\":1,\"op\":\"stat\0us\"}",
        &deep,
        &deep_field,
    ]
    .iter()
    .map(|s| s.as_bytes().to_vec())
    .chain([b"{\"v\":1,\"op\":\"\xc3\x28\"}".to_vec(), vec![0; 64]])
    .collect();
    for c in &cases {
        refused_as_malformed(request(c, false), c);
    }
    // what does not fit in a datagram is refused before it is read, valid or not
    let ok = br#"{"v":1,"op":"status"}"#;
    assert_eq!(request(ok, false).unwrap().op, Op::Status);
    let e = request(ok, true).unwrap_err();
    assert_eq!(
        (e.kind, e.message.as_str()),
        (ErrorKind::Protocol, "message too large")
    );
}

#[test]
fn oversized_datagrams_are_cut_and_refused() {
    use hyprseatd::unix::{recv, send, seqpacket_pair};
    use std::time::Duration;
    let (a, b) = seqpacket_pair().unwrap();
    let wait = Some(Duration::from_secs(1));
    // as much as fits: read whole, and judged for what it says
    send(&a, &vec![b' '; MAX_MESSAGE], &[]).unwrap();
    let d = recv(&b, MAX_MESSAGE, wait).unwrap();
    assert!(!d.truncated && d.data.len() == MAX_MESSAGE);
    refused_as_malformed(request(&d.data, d.truncated), b"spaces");
    // one byte more: cut, and refused as such
    let mut big = br#"{"v":1,"op":"status"}"#.to_vec();
    big.resize(MAX_MESSAGE + 1, b' ');
    send(&a, &big, &[]).unwrap();
    let d = recv(&b, MAX_MESSAGE, wait).unwrap();
    assert!(d.truncated && d.data.len() == MAX_MESSAGE);
    let e = request(&d.data, d.truncated).unwrap_err();
    assert_eq!(e.message, "message too large");
}
