//! Who is signed in at the computer's own seats, as logind says: each session that has a seat, since
//! when, and whether it is locked. Asked once, and again when logind says that something changed:
//! while nothing happens, nothing runs.

use std::rc::Rc;
use std::time::Duration;

use gio::prelude::*;
use serde_json::{json, Value};

const LOGIND: &str = "org.freedesktop.login1";
const PATH: &str = "/org/freedesktop/login1";
const MANAGER: &str = "org.freedesktop.login1.Manager";
const SESSION: &str = "org.freedesktop.login1.Session";
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";

/// How long before the bus is tried again, when it is not there or has gone.
const AGAIN: Duration = Duration::from_secs(5);

const NEVER: Option<&gio::Cancellable> = None;

/// A connection of its own to a bus: GIO's shared one ends the program when the bus goes.
fn connect(bus: &str) -> Result<gio::DBusConnection, glib::Error> {
    gio::DBusConnection::for_address_sync(
        bus,
        gio::DBusConnectionFlags::AUTHENTICATION_CLIENT
            | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
        None,
        NEVER,
    )
}

fn call(
    conn: &gio::DBusConnection,
    path: &str,
    interface: &str,
    method: &str,
    with: Option<&glib::Variant>,
) -> Result<glib::Variant, glib::Error> {
    conn.call_sync(
        Some(LOGIND),
        path,
        interface,
        method,
        with,
        None,
        gio::DBusCallFlags::NONE,
        5000,
        NEVER,
    )
}

/// The sessions with a seat: `{session, uid, user, seat, class, since, locked}`, `since` in seconds
/// since the epoch.
fn list(conn: &gio::DBusConnection) -> Result<Value, glib::Error> {
    // each: session, uid, user, seat, leader, class, tty, idle, idle since, path
    let all = call(conn, PATH, MANAGER, "ListSessionsEx", None)?;
    let mut out = Vec::new();
    for s in all.child_value(0).iter() {
        let text = |i: usize| s.child_value(i).str().unwrap_or_default().to_string();
        let seat = text(3);
        if seat.is_empty() {
            continue;
        }
        // (none, if it has just ended: logind says so next)
        let about = call(
            conn,
            &text(9),
            PROPERTIES,
            "GetAll",
            Some(&(SESSION,).to_variant()),
        )
        .map(|r| glib::VariantDict::new(Some(&r.child_value(0))))
        .ok();
        let since = about
            .as_ref()
            .and_then(|a| a.lookup::<u64>("Timestamp").ok().flatten())
            .map(|us| us / 1_000_000);
        let locked = about
            .as_ref()
            .and_then(|a| a.lookup::<bool>("LockedHint").ok().flatten())
            .unwrap_or(false);
        out.push(json!({
            "session": text(0),
            "uid": s.child_value(1).get::<u32>(),
            "user": text(2),
            "seat": seat,
            "class": text(5),
            "since": since,
            "locked": locked,
        }));
    }
    Ok(Value::Array(out))
}

/// Gives `tell` the sessions, and again each time one starts, ends or changes (locked, ...), for as
/// long as the program runs.
pub fn follow(tell: impl Fn(Value) + 'static) -> ! {
    let tell = Rc::new(tell);
    loop {
        let bus = gio::dbus_address_get_for_bus_sync(gio::BusType::System, NEVER);
        if let Err(e) = bus
            .map_err(|e| e.to_string())
            .and_then(|bus| follow_on(&bus, &tell))
        {
            eprintln!("hyprseat-app: logind: {e}");
        }
        std::thread::sleep(AGAIN);
    }
}

/// Until the bus goes.
fn follow_on(bus: &str, tell: &Rc<impl Fn(Value) + 'static>) -> Result<(), String> {
    let ctx = glib::MainContext::new();
    ctx.with_thread_default(|| {
        let conn = connect(bus).map_err(|e| e.to_string())?;
        let main = glib::MainLoop::new(Some(&ctx), false);
        {
            let main = main.clone();
            conn.connect_closed(move |_, _, _| main.quit());
        }
        let again = {
            let (conn, tell) = (conn.clone(), Rc::clone(tell));
            Rc::new(move || match list(&conn) {
                Ok(v) => tell(v),
                Err(e) => eprintln!("hyprseat-app: logind: {e}"),
            })
        };
        // whose signal, which one, about what: a session's own changes, and logind back after a
        // restart
        let _told: Vec<gio::SignalSubscription> = [
            (LOGIND, MANAGER, "SessionNew", None),
            (LOGIND, MANAGER, "SessionRemoved", None),
            (LOGIND, PROPERTIES, "PropertiesChanged", Some(SESSION)),
            (
                "org.freedesktop.DBus",
                "org.freedesktop.DBus",
                "NameOwnerChanged",
                Some(LOGIND),
            ),
        ]
        .into_iter()
        .map(|(sender, interface, signal, about)| {
            let again = Rc::clone(&again);
            conn.subscribe_to_signal(
                Some(sender),
                Some(interface),
                Some(signal),
                None,
                about,
                gio::DBusSignalFlags::NONE,
                move |_| again(),
            )
        })
        .collect();
        // asked once those are heard: nothing is missed in between
        again();
        main.run();
        Ok(())
    })
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::sync::{mpsc, Arc, Mutex};

    const LOGIND_XML: &str = r#"<node>
<interface name="org.freedesktop.login1.Manager">
  <method name="ListSessionsEx"><arg type="a(sussussbto)" direction="out"/></method>
  <signal name="SessionNew"><arg type="s"/><arg type="o"/></signal>
</interface>
<interface name="org.freedesktop.login1.Session">
  <property name="Timestamp" type="t" access="read"/>
  <property name="LockedHint" type="b" access="read"/>
</interface>
</node>"#;

    /// A bus of the test's own.
    struct Bus(Child, String);

    impl Bus {
        fn start() -> Option<Bus> {
            let mut child = Command::new("dbus-daemon")
                .args(["--session", "--nofork", "--print-address=1"])
                .stdout(Stdio::piped())
                .spawn()
                .ok()?;
            let mut address = String::new();
            BufReader::new(child.stdout.take()?)
                .read_line(&mut address)
                .ok()?;
            Some(Bus(child, address.trim().to_string()))
        }
    }

    impl Drop for Bus {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A session as this logind has it: its id, its user, its seat, locked or not.
    type Session = (&'static str, &'static str, &'static str, bool);

    fn path_of(id: &str) -> String {
        format!("{PATH}/session/_3{id}")
    }

    #[derive(Default)]
    struct Logind {
        sessions: Vec<Session>,
        /// How many times the list was asked for.
        asked: u32,
    }

    /// Serves `state` as logind would, on a thread of its own, until the bus goes.
    fn logind(bus: &str, state: Arc<Mutex<Logind>>) -> gio::DBusConnection {
        let (tx, rx) = mpsc::channel();
        let bus = bus.to_string();
        std::thread::spawn(move || {
            let ctx = glib::MainContext::new();
            ctx.with_thread_default(|| {
                let conn = connect(&bus).unwrap();
                let main = glib::MainLoop::new(Some(&ctx), false);
                let end = main.clone();
                conn.connect_closed(move |_, _, _| end.quit());
                let xml = gio::DBusNodeInfo::for_xml(LOGIND_XML).unwrap();
                let s = Arc::clone(&state);
                conn.register_object(PATH, &xml.lookup_interface(MANAGER).unwrap())
                    .method_call(move |_, _, _, _, _, _, inv| {
                        let mut s = s.lock().unwrap();
                        s.asked += 1;
                        let list: Vec<glib::Variant> = (s.sessions.iter())
                            .map(|&(id, user, seat, _)| {
                                let path = glib::variant::ObjectPath::try_from(path_of(id));
                                let (leader, tty) = (7u32, "");
                                (
                                    id,
                                    1000u32,
                                    user,
                                    seat,
                                    leader,
                                    "user",
                                    tty,
                                    false,
                                    0u64,
                                    path.unwrap(),
                                )
                                    .to_variant()
                            })
                            .collect();
                        let ty = glib::VariantTy::new("(sussussbto)").unwrap();
                        let list = glib::Variant::array_from_iter_with_type(ty, list);
                        inv.return_value(Some(&glib::Variant::tuple_from_iter([list])));
                    })
                    .build()
                    .unwrap();
                for id in ["1", "2", "3"] {
                    let s = Arc::clone(&state);
                    conn.register_object(&path_of(id), &xml.lookup_interface(SESSION).unwrap())
                        .property(move |_, _, _, _, name| match name {
                            "Timestamp" => 1_700_000_000_000_000u64.to_variant(),
                            _ => (s.lock().unwrap().sessions.iter())
                                .any(|x| x.0 == id && x.3)
                                .to_variant(),
                        })
                        .build()
                        .unwrap();
                }
                // (not GIO's own_name: its Rust closure aborts when the bus goes)
                let bus = "org.freedesktop.DBus";
                let name = (LOGIND, 0u32).to_variant();
                conn.call_sync(
                    Some(bus),
                    "/org/freedesktop/DBus",
                    bus,
                    "RequestName",
                    Some(&name),
                    None,
                    gio::DBusCallFlags::NONE,
                    5000,
                    NEVER,
                )
                .unwrap();
                tx.send(conn).unwrap();
                main.run();
            })
            .unwrap();
        });
        rx.recv_timeout(Duration::from_secs(10)).unwrap()
    }

    #[test]
    fn sessions_are_told_when_they_change_and_not_asked_for_otherwise() {
        let Some(bus) = Bus::start() else {
            eprintln!("skipped: no dbus-daemon here");
            return;
        };
        let state = Arc::new(Mutex::new(Logind {
            // the second has no seat: a user manager, somebody at one of Hyprseat's
            sessions: vec![("1", "anna", "seat0", false), ("2", "marco", "", false)],
            asked: 0,
        }));
        let conn = logind(&bus.1, Arc::clone(&state));
        let (tx, rx) = mpsc::channel();
        let address = bus.1.clone();
        let follower =
            std::thread::spawn(move || follow_on(&address, &Rc::new(move |v| tx.send(v).unwrap())));
        let next = || rx.recv_timeout(Duration::from_secs(10)).unwrap();
        let anna = |locked: bool| {
            json!({"session": "1", "uid": 1000, "user": "anna", "seat": "seat0", "class": "user",
                "since": 1_700_000_000, "locked": locked})
        };
        assert_eq!(next(), json!([anna(false)]));

        // she locks her screen
        state.lock().unwrap().sessions[0].3 = true;
        let changed = (
            SESSION,
            std::collections::HashMap::from([("LockedHint", true.to_variant())]),
            Vec::<String>::new(),
        );
        conn.emit_signal(
            None,
            &path_of("1"),
            PROPERTIES,
            "PropertiesChanged",
            Some(&changed.to_variant()),
        )
        .unwrap();
        assert_eq!(next(), json!([anna(true)]));

        // another session
        state
            .lock()
            .unwrap()
            .sessions
            .push(("3", "luca", "seat1", false));
        let new = glib::variant::ObjectPath::try_from(path_of("3")).unwrap();
        conn.emit_signal(
            None,
            PATH,
            MANAGER,
            "SessionNew",
            Some(&("3", new).to_variant()),
        )
        .unwrap();
        let both = next();
        assert_eq!(both[0], anna(true));
        assert_eq!(
            (&both[1]["user"], &both[1]["seat"]),
            (&json!("luca"), &json!("seat1"))
        );

        // nothing happens: nothing is asked
        assert!(rx.recv_timeout(Duration::from_millis(300)).is_err());
        assert_eq!(state.lock().unwrap().asked, 3);

        // the bus goes: that is the end of this round, not of the program
        drop(bus);
        assert_eq!(follower.join().unwrap(), Ok(()));
    }
}
