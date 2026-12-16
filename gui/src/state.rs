//! What the app shows: everything the service reports, asked again when it says something changed.

use crate::i18n::tr;
use crate::trf;
use hyprseatd::api::{self, Op};
use hyprseatd::policy::Policy;

use crate::client;

#[derive(Clone, Debug, Default)]
pub struct Snapshot {
    /// The service answered; when false, `error` says why not.
    pub reached: bool,
    pub error: Option<String>,
    pub me: String,
    pub admin: bool,
    pub seats: Vec<api::SeatStatus>,
    pub devices: Vec<api::Device>,
    pub outputs: Vec<api::Output>,
    pub media: Vec<api::Media>,
    pub audio: Vec<api::Audio>,
    /// The daemon runs its sound service (the audio broker).
    pub sound: bool,
    pub policy: Policy,
    pub setups: Vec<api::Setup>,
    pub current: Option<String>,
    /// This computer's login screen is Hyprseat's (None: the service leaves it alone).
    pub login_screen: Option<bool>,
}

fn my_name() -> String {
    // screenshots against the stand-in, as one of its users (the real service goes by the socket's
    // peer, never by this)
    #[cfg(debug_assertions)]
    if let Ok(name) = std::env::var("HYPRSEAT_SHOT_AS") {
        return name;
    }
    // SAFETY: plain query.
    let uid = unsafe { libc::getuid() };
    hyprseatd::seat::User::name_of(uid).unwrap_or_else(|| uid.to_string())
}

/// Everything, blocking (on a worker thread).
pub fn load() -> Snapshot {
    let mut s = Snapshot {
        me: my_name(),
        ..Snapshot::default()
    };
    let seats = match client::call(Op::Status) {
        Ok(r) => r.seats.unwrap_or_default(),
        Err(e) => {
            s.error = Some(e);
            return s;
        }
    };
    s.reached = true;
    s.seats = seats;
    // a refusal is ordinary for someone who is not an admin; anything else is worth a line
    let get = |op: Op| {
        let what = format!("{op:?}");
        client::call(op)
            .map_err(|e| {
                if !e.contains("not an admin") {
                    eprintln!(
                        "hyprseat-app: {}: {e}",
                        what.split([' ', '{']).next().unwrap_or("")
                    );
                }
            })
            .ok()
    };
    if let Some(r) = get(Op::Policy) {
        s.policy = r.policy.unwrap_or_default();
    }
    s.admin = s.policy.admins.contains(&s.me);
    if let Some(r) = get(Op::Devices) {
        s.devices = r.devices.unwrap_or_default();
    }
    if let Some(r) = get(Op::Outputs) {
        s.outputs = r.outputs.unwrap_or_default();
    }
    if let Some(r) = get(Op::Media) {
        s.media = r.media.unwrap_or_default();
    }
    match client::call(Op::Audio {
        output: None,
        to: None,
    }) {
        Ok(r) => {
            s.audio = r.audio.unwrap_or_default();
            s.sound = true;
        }
        // an ordinary state: the speakers of the screens are the desktop's, as without Hyprseat
        Err(e) if e.contains("no audio broker") => {}
        Err(e) => eprintln!("hyprseat-app: Audio: {e}"),
    }
    if let Some(r) = get(Op::Setups) {
        s.setups = r.setups.unwrap_or_default();
        s.current = r.current;
    }
    if let Some(r) = get(Op::Hello) {
        s.login_screen = r.login_screen;
    }
    s
}

impl Snapshot {
    /// Seats in the order they are numbered: the admin's own desktop is 1, then by name.
    pub fn numbered(&self) -> Vec<&api::SeatStatus> {
        let mut v: Vec<_> = self.seats.iter().collect();
        v.sort_by(|a, b| a.seat.cmp(&b.seat));
        v
    }

    /// A seat's number (2 and up; 1 is "Your desktop").
    pub fn number(&self, seat: &str) -> Option<usize> {
        self.numbered()
            .iter()
            .position(|s| s.seat == seat)
            .map(|i| i + 2)
    }

    /// Outputs that show the caller's own desktop: connected, driven, and no seat's.
    pub fn mine(&self, o: &api::Output) -> bool {
        o.seat.is_none() && o.enabled && o.connected
    }

    /// Plugged in, and nobody's: what a new seat can take.
    pub fn free(&self, o: &api::Output) -> bool {
        o.seat.is_none() && o.connected && !o.enabled
    }

    pub fn output(&self, name: &str) -> Option<&api::Output> {
        self.outputs.iter().find(|o| o.name == name)
    }

    pub fn device(&self, id: &str) -> Option<&api::Device> {
        self.devices.iter().find(|d| d.id == id)
    }
}

/// A screen as people call it: its model, or its maker's name, or its connector.
pub fn screen_name(o: &api::Output) -> String {
    // a laptop's panel says little about itself (a part number), and it is the one in front of
    // you anyway
    let built_in = ["eDP", "LVDS", "DSI"].iter().any(|p| o.name.starts_with(p));
    if built_in {
        return tr("Built-in screen");
    }
    if !o.model.is_empty() {
        let maker = maker_name(&o.maker);
        if maker.is_empty() || o.model.to_lowercase().starts_with(&maker.to_lowercase()) {
            return o.model.clone();
        }
        return format!("{maker} {}", o.model);
    }
    match maker_name(&o.maker) {
        "" => o.name.clone(),
        m => trf!("{m} screen", m = m),
    }
}

/// The makers of most monitors, by their PNP id.
pub fn maker_name(pnp: &str) -> &str {
    match pnp {
        "ACR" => "Acer",
        "AOC" => "AOC",
        "AUO" => "AU Optronics",
        "AUS" => "ASUS",
        "BNQ" => "BenQ",
        "BOE" => "BOE",
        "DEL" => "Dell",
        "GBT" => "Gigabyte",
        "GSM" => "LG",
        "HPN" | "HWP" => "HP",
        "IVM" => "iiyama",
        "LEN" => "Lenovo",
        "LGD" => "LG Display",
        "MSI" => "MSI",
        "NEC" => "NEC",
        "PHL" => "Philips",
        "SAM" => "Samsung",
        "SDC" => "Samsung Display",
        "SNY" => "Sony",
        "VSC" => "ViewSonic",
        _ => pnp,
    }
}

/// "Keyboard, mouse": what a list of devices is, in words.
pub fn devices_in_words(s: &Snapshot, ids: &[String]) -> String {
    if ids.is_empty() {
        return tr("no devices");
    }
    let names: Vec<String> = ids
        .iter()
        .map(|id| match s.device(id) {
            Some(d) if d.hub => tr("USB hub"),
            Some(d) => d.name.clone(),
            None if !id.contains(':') => trf!("Port {id}", id = id),
            None => tr("Unplugged device"),
        })
        .collect();
    if names.len() <= 2 {
        names.join(", ")
    } else {
        trf!(
            "{names}, {n} more",
            names = names[..2].join(", "),
            n = names.len() - 2
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn out(name: &str, maker: &str, model: &str) -> api::Output {
        api::Output {
            name: name.into(),
            card: "card1".into(),
            connected: true,
            enabled: true,
            maker: maker.into(),
            model: model.into(),
            mode: None,
            seat: None,
            size_mm: None,
        }
    }

    #[test]
    fn screens_are_named_as_people_would() {
        assert_eq!(
            screen_name(&out("HDMI-A-1", "SAM", "LS27A600U")),
            "Samsung LS27A600U"
        );
        assert_eq!(
            screen_name(&out("DP-1", "DEL", "DELL U2723QE")),
            "DELL U2723QE"
        );
        assert_eq!(screen_name(&out("DP-2", "GSM", "")), "LG screen");
        assert_eq!(screen_name(&out("eDP-1", "", "")), "Built-in screen");
        assert_eq!(
            screen_name(&out("eDP-1", "SDC", "ATNA60HU01-0")),
            "Built-in screen"
        );
        assert_eq!(screen_name(&out("Virtual-2", "", "")), "Virtual-2");
        assert_eq!(screen_name(&out("DP-3", "XYZ", "")), "XYZ screen");
    }

    #[test]
    fn seats_are_numbered_by_name_after_yours() {
        let seat = |n: &str| api::SeatStatus {
            seat: n.into(),
            user: String::new(),
            outputs: vec![],
            devices: vec![],
            state: "running".into(),
            pid: None,
            stopping: None,
            number: 0,
            colour: 0,
        };
        let s = Snapshot {
            seats: vec![seat("tv"), seat("kids"), seat("study")],
            ..Snapshot::default()
        };
        assert_eq!(s.number("kids"), Some(2));
        assert_eq!(s.number("study"), Some(3));
        assert_eq!(s.number("tv"), Some(4));
        assert_eq!(s.number("nope"), None);
    }
}
