//! The daemon: recovery at startup, the API socket, one thread per client and per seat.

use crate::api::{self, Device, ErrorKind, Op, Request, Response, SeatStatus};
use crate::input::{self, Removable, UsbId};
use crate::policy::{Policy, Role};
use crate::provider::Providers;
use crate::seat::{self, Config, Live, Seat, Spec, User};
use crate::unix;
use std::collections::BTreeMap;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::Duration;

enum State {
    Starting,
    Running {
        stop: OwnedFd,
        /// Written when a display provider of the seat's owner connects.
        wake: OwnedFd,
        /// Written when `live.requests` has something for the seat's thread.
        control: OwnedFd,
        live: Arc<Live>,
    },
}

struct Entry {
    spec: Spec,
    state: State,
}

impl Entry {
    /// The user the seat runs for now: named at start, or logged in.
    fn user(&self) -> Option<String> {
        match &self.state {
            State::Running { live, .. } => live.user.lock().unwrap().clone(),
            State::Starting => self.spec.user.as_ref().map(|u| u.name.clone()),
        }
    }
}

/// A running seat's way to the daemon.
struct Port {
    d: Arc<Daemon>,
    id: String,
    name: String,
    owner: u32,
    output: String,
}

impl seat::Daemon for Port {
    fn new_agent(&self) -> io::Result<OwnedFd> {
        self.d.providers.lease(self.owner, &self.output, &self.name)
    }

    fn claim(&self, user: &str) -> Result<User, String> {
        if !self
            .d
            .policy
            .read()
            .unwrap()
            .users
            .iter()
            .any(|u| u == user)
        {
            return Err(format!("{user} may not use a secondary seat"));
        }
        let u = User::by_name(user).ok_or_else(|| format!("no user {user}"))?;
        if u.uid == 0 {
            return Err("not as root".into());
        }
        let seats = self.d.seats.lock().unwrap();
        if let Some(e) = seats
            .values()
            .find(|e| e.spec.name != self.id && e.user().as_deref() == Some(user))
        {
            return Err(format!(
                "{user} is already using seat {}",
                e.spec.name.trim_start_matches("seat-hyprseat-")
            ));
        }
        match seats.get(&self.id).map(|e| &e.state) {
            Some(State::Running { live, .. }) => {
                *live.user.lock().unwrap() = Some(user.to_string());
                Ok(u)
            }
            _ => Err("the seat is going away".into()),
        }
    }
}

pub struct Daemon {
    cfg: Config,
    policy: RwLock<Policy>,
    /// Where the policy is written when an admin edits it; None: not editable (tests).
    policy_path: Option<PathBuf>,
    seats: Mutex<BTreeMap<String, Entry>>,
    providers: Providers,
    /// Signalled whenever a seat goes away.
    gone: Condvar,
    /// Set when the daemon is stopping: no new seats.
    quitting: AtomicBool,
    /// One device move at a time.
    assigning: Mutex<()>,
}

fn log(msg: impl AsRef<str>) {
    eprintln!("hyprseatd: {}", msg.as_ref());
}

fn parse_device(s: &str) -> Option<UsbId> {
    let mut it = s.splitn(3, ':');
    Some(UsbId {
        port: it.next()?.into(),
        vendor: it.next()?.into(),
        product: it.next()?.into(),
    })
}

fn device_string(id: &UsbId) -> String {
    format!("{}:{}:{}", id.port, id.vendor, id.product)
}

fn pipe() -> io::Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0; 2];
    // SAFETY: fds has room for both ends.
    if unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: new descriptors, ours.
    Ok(unsafe { (OwnedFd::from_raw_fd(fds[0]), OwnedFd::from_raw_fd(fds[1])) })
}

impl Daemon {
    pub fn new(mut cfg: Config, policy: Policy, policy_path: Option<PathBuf>) -> Arc<Self> {
        // root's by hand: a change needs a restart
        cfg.host.allow_ports = policy.allow_ports.clone();
        Arc::new(Daemon {
            cfg,
            policy: RwLock::new(policy),
            policy_path,
            seats: Mutex::new(BTreeMap::new()),
            providers: Providers::default(),
            gone: Condvar::new(),
            quitting: AtomicBool::new(false),
            assigning: Mutex::new(()),
        })
    }

    /// Releases input that seats of a previous run left isolated: none of them runs any more (their
    /// compositors and agents end with the daemon that supervised them).
    pub fn recover(&self) {
        self.recover_except(&[]);
    }

    /// Enables ports a replug left disabled and releases every isolated seat not in `running`;
    /// returns what it did.
    fn recover_except(&self, running: &[String]) -> Vec<String> {
        let mut done = Vec::new();
        // first the ports a replug left disabled, so that their devices exist again
        match input::enable_pending_ports(&self.cfg.host) {
            Ok(ports) => {
                for port in ports {
                    log(format!(
                        "{port}: enabled again, a previous run died while replugging it"
                    ));
                    done.push(format!("port {port} enabled again"));
                }
            }
            Err(e) => log(format!("cannot enable ports left disabled: {e}")),
        }
        match input::isolated_seats(&self.cfg.host) {
            Ok(seats) => {
                for (seat, devices) in seats.into_iter().filter(|(s, _)| !running.contains(s)) {
                    log(format!("{seat}: releasing input no seat holds"));
                    match input::release(&self.cfg.host, &seat, &devices) {
                        Ok(()) => done.push(format!(
                            "input of {} released",
                            seat.trim_start_matches("seat-hyprseat-")
                        )),
                        Err(e) => log(format!("{seat}: {e}")),
                    }
                }
            }
            Err(e) => log(format!("cannot read the isolation rules: {e}")),
        }
        done
    }

    /// Serves the API socket until `quit` becomes readable; then stops every seat.
    pub fn serve(self: &Arc<Self>, listener: OwnedFd, quit: &OwnedFd) {
        loop {
            let mut fds = [
                libc::pollfd {
                    fd: listener.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
                libc::pollfd {
                    fd: quit.as_raw_fd(),
                    events: libc::POLLIN,
                    revents: 0,
                },
            ];
            // SAFETY: a valid array of pollfds.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, -1) } < 0 {
                continue; // EINTR
            }
            if fds[1].revents != 0 {
                break;
            }
            match unix::accept(&listener) {
                Ok(client) => {
                    let d = Arc::clone(self);
                    thread::spawn(move || d.client(client));
                }
                Err(e) => log(format!("accept: {e}")),
            }
        }
        self.stop_all();
    }

    /// Stops every seat, including those still starting when it is called.
    fn stop_all(&self) {
        self.quitting.store(true, Ordering::SeqCst);
        let mut seats = self.seats.lock().unwrap();
        while !seats.is_empty() {
            for e in seats.values() {
                if let State::Running { stop, .. } = &e.state {
                    let _ = write_byte(stop);
                }
            }
            seats = self
                .gone
                .wait_timeout(seats, Duration::from_millis(200))
                .unwrap()
                .0;
        }
    }

    fn client(self: Arc<Self>, sock: OwnedFd) {
        let Ok(peer) = unix::peer(&sock) else { return };
        loop {
            let d = match unix::recv(&sock, api::MAX_MESSAGE, None) {
                Ok(d) if d.hangup() => return,
                Ok(d) => d,
                Err(_) => return,
            };
            let mut provide = false;
            let resp = if d.truncated {
                Response::err(ErrorKind::Protocol, "message too large")
            } else {
                match serde_json::from_slice::<Request>(&d.data) {
                    Err(e) => Response::err(ErrorKind::Protocol, format!("bad request: {e}")),
                    Ok(r) if r.v != api::VERSION => {
                        Response::err(ErrorKind::Protocol, format!("unsupported version {}", r.v))
                    }
                    Ok(Request {
                        op: Op::Provide, ..
                    }) if d.fds.is_empty() => match self.may_provide(peer) {
                        Ok(()) => {
                            provide = true;
                            Response::ok()
                        }
                        Err(m) => Response::err(ErrorKind::Refused, m),
                    },
                    Ok(r) => self.handle(peer, r.op, d.fds),
                }
            };
            let bytes = serde_json::to_vec(&resp).unwrap_or_default();
            if unix::send(&sock, &bytes, &[]).is_err() {
                return;
            }
            if provide {
                // from now on the daemon asks and the provider answers, on this connection
                log(format!("display provider of {} connected", peer.uid));
                self.providers.add(peer.uid, sock);
                self.wake(peer.uid);
                return;
            }
        }
    }

    /// Admins: they lend outputs and devices, recover, edit the policy.
    fn is_admin(&self, peer: unix::Peer) -> Result<(), String> {
        let user = User::name_of(peer.uid).ok_or("unknown requester")?;
        if self.policy.read().unwrap().admins.contains(&user) {
            Ok(())
        } else {
            Err(format!("{user} is not an admin (policy: admin)"))
        }
    }

    fn may_provide(&self, peer: unix::Peer) -> Result<(), String> {
        self.is_admin(peer)
    }

    /// Tells the seats of `uid` waiting for their output that a provider is there.
    fn wake(&self, uid: u32) {
        for e in self.seats.lock().unwrap().values() {
            if let State::Running { wake, .. } = &e.state {
                if e.spec.owner == uid {
                    let _ = write_byte(wake);
                }
            }
        }
    }

    fn handle(self: &Arc<Self>, peer: unix::Peer, op: Op, fds: Vec<OwnedFd>) -> Response {
        if !fds.is_empty() {
            return Response::err(ErrorKind::Protocol, "wrong number of descriptors");
        }
        match op {
            Op::Hello => Response {
                version: Some(api::VERSION),
                daemon: Some(env!("CARGO_PKG_VERSION").into()),
                provider: Some(self.providers.has(peer.uid)),
                ..Response::ok()
            },
            Op::Recover => self.recover_op(peer),
            Op::Policy => Response {
                policy: Some(self.policy.read().unwrap().clone()),
                ..Response::ok()
            },
            Op::PolicyEdit { add, role, name } => self.edit_policy(peer, add, &role, &name),
            Op::Devices => self.devices(),
            Op::Status => self.status(),
            Op::Provide => Response::err(ErrorKind::Protocol, "provide takes no descriptors"),
            Op::Start {
                seat,
                user,
                output,
                devices,
            } => self.start(peer, &seat, user.as_deref(), &output, &devices),
            Op::Stop { seat } => self.stop(peer, &seat),
            Op::Assign { device, seat } => match self.assign(peer, &device, seat.as_deref()) {
                Ok(()) => Response::ok(),
                Err((kind, m)) => Response::err(kind, m),
            },
        }
    }

    fn devices(&self) -> Response {
        let held: BTreeMap<UsbId, String> = {
            let seats = self.seats.lock().unwrap();
            seats
                .values()
                .flat_map(|e| {
                    e.spec
                        .devices
                        .iter()
                        .map(|d| (d.clone(), e.spec.name.clone()))
                })
                .collect()
        };
        match input::list(&self.cfg.host) {
            Ok(list) => Response {
                devices: Some(
                    list.into_iter()
                        .map(|d| Device {
                            id: device_string(&d.id),
                            name: d.name.clone(),
                            removable: format!("{:?}", d.removable).to_lowercase(),
                            selectable: d.removable == Removable::Removable
                                || (d.removable == Removable::Unknown
                                    && self.cfg.host.allow_ports.contains(&d.id.port)),
                            seat: held
                                .get(&d.id)
                                .map(|s| s.trim_start_matches("seat-hyprseat-").to_string()),
                        })
                        .collect(),
                ),
                ..Response::ok()
            },
            Err(e) => Response::err(ErrorKind::Failed, e.to_string()),
        }
    }

    fn status(&self) -> Response {
        let seats = self.seats.lock().unwrap();
        let list = seats
            .values()
            .map(|e| SeatStatus {
                seat: e.spec.name.trim_start_matches("seat-hyprseat-").to_string(),
                user: e.user().unwrap_or_else(|| "-".into()),
                output: e.spec.output.clone(),
                devices: e.spec.devices.iter().map(device_string).collect(),
                state: match &e.state {
                    State::Starting => "starting".into(),
                    State::Running { live, .. } if !live.leased.load(Ordering::SeqCst) => {
                        "waiting".into()
                    }
                    State::Running { live, .. } if live.greeter.load(Ordering::SeqCst) => {
                        "greeter".into()
                    }
                    State::Running { .. } => "running".into(),
                },
                pid: match &e.state {
                    State::Running { live, .. } => {
                        Some(live.pid.load(Ordering::SeqCst)).filter(|p| *p != 0)
                    }
                    State::Starting => None,
                },
            })
            .collect();
        Response {
            seats: Some(list),
            ..Response::ok()
        }
    }

    /// Checks a start request against the policy and the seats already there; reserves the seat.
    fn authorize(
        &self,
        peer: unix::Peer,
        name: &str,
        user: Option<&str>,
        output: &str,
        devices: &[String],
    ) -> Result<Spec, String> {
        if self.quitting.load(Ordering::SeqCst) {
            return Err("hyprseatd is stopping".into());
        }
        self.is_admin(peer)?;
        let user = match user {
            Some(user) => {
                if !self.policy.read().unwrap().users.iter().any(|u| u == user) {
                    return Err(format!("{user} may not use a seat (policy: user)"));
                }
                let user = User::by_name(user).ok_or(format!("no user {user}"))?;
                if user.uid == 0 || user.uid == peer.uid {
                    return Err("a secondary seat runs as another, unprivileged user".into());
                }
                Some(user)
            }
            None => {
                self.greeter_account()?;
                None
            }
        };
        let id = seat::seat_id(name).ok_or(format!("bad seat name {name:?}"))?;
        if !seat::valid_output(output) {
            return Err(format!("bad output name {output:?}"));
        }
        if devices.is_empty() {
            return Err("a seat needs at least one input device".into());
        }
        let ids: Vec<UsbId> = devices
            .iter()
            .map(|d| parse_device(d).ok_or(format!("bad device {d:?}")))
            .collect::<Result<_, _>>()?;
        for id in &ids {
            input::resolve(&self.cfg.host, id).map_err(|e| e.to_string())?;
        }
        let mut seats = self.seats.lock().unwrap();
        if seats.contains_key(&id) {
            return Err(format!("seat {name} already exists"));
        }
        for e in seats.values() {
            if e.spec.output == output {
                return Err(format!("{output} already belongs to seat {}", e.spec.name));
            }
            if let Some(u) = user
                .as_ref()
                .filter(|u| e.user().as_deref() == Some(&u.name))
            {
                return Err(format!("{} already runs seat {}", u.name, e.spec.name));
            }
            if let Some(d) = ids.iter().find(|d| e.spec.devices.contains(d)) {
                return Err(format!(
                    "{} already belongs to seat {}",
                    device_string(d),
                    e.spec.name
                ));
            }
        }
        let spec = Spec {
            name: id.clone(),
            user,
            output: output.into(),
            devices: ids,
            owner: peer.uid,
        };
        seats.insert(
            id,
            Entry {
                spec: spec.clone(),
                state: State::Starting,
            },
        );
        Ok(spec)
    }

    /// The account login screens run as.
    fn greeter_account(&self) -> Result<User, String> {
        let name = self
            .policy
            .read()
            .unwrap()
            .greeter
            .clone()
            .ok_or("no login screen: the policy names no greeter account (start --user)")?;
        let name = name.as_str();
        let u = User::by_name(name).ok_or(format!("no greeter account {name}"))?;
        if u.uid == 0 {
            return Err("the greeter account cannot be root".into());
        }
        Ok(u)
    }

    fn start(
        self: &Arc<Self>,
        peer: unix::Peer,
        name: &str,
        user: Option<&str>,
        output: &str,
        devices: &[String],
    ) -> Response {
        let spec = match self.authorize(peer, name, user, output, devices) {
            Ok(s) => s,
            Err(m) => return Response::err(ErrorKind::Refused, m),
        };
        let id = spec.name.clone();
        let agent = match self.providers.lease(peer.uid, output, name) {
            Ok(a) => a,
            Err(e) => {
                self.seats.lock().unwrap().remove(&id);
                self.gone.notify_all();
                return Response::err(ErrorKind::Refused, e.to_string());
            }
        };
        log(format!(
            "{id}: starting for {} on {output} {}",
            peer.uid,
            user.map_or("with a login screen".into(), |u| format!("as {u}"))
        ));
        let greeter = if user.is_none() {
            self.greeter_account().ok()
        } else {
            None
        };
        let mut seat = match Seat::start(&self.cfg, spec, agent, greeter) {
            Ok(s) => s,
            Err(e) => {
                log(format!("{id}: {e}"));
                self.seats.lock().unwrap().remove(&id);
                self.gone.notify_all();
                let kind = if matches!(e, seat::Error::Refused(_)) {
                    ErrorKind::Refused
                } else {
                    ErrorKind::Failed
                };
                return Response::err(kind, e.to_string());
            }
        };
        let (stop_r, stop_w, wake_r, wake_w, control_r, control_w) =
            match pipe().and_then(|(a, b)| {
                let (c, d) = pipe()?;
                let (e, f) = pipe()?;
                Ok((a, b, c, d, e, f))
            }) {
                Ok(p) => p,
                Err(e) => {
                    seat.stop(&self.cfg);
                    self.seats.lock().unwrap().remove(&id);
                    self.gone.notify_all();
                    return Response::err(ErrorKind::Failed, e.to_string());
                }
            };
        if let Some(e) = self.seats.lock().unwrap().get_mut(&id) {
            e.state = State::Running {
                stop: stop_w,
                wake: wake_w,
                control: control_w,
                live: seat.live(),
            };
        }
        log(format!("{id}: running"));
        let d = Arc::clone(self);
        let port = Port {
            d: Arc::clone(self),
            id: id.clone(),
            name: name.to_string(),
            owner: peer.uid,
            output: output.to_string(),
        };
        thread::spawn(move || {
            let why = seat.run(&d.cfg, &stop_r, &wake_r, &control_r, &port);
            log(format!("{id}: ending: {why}"));
            seat.stop(&d.cfg);
            d.seats.lock().unwrap().remove(&id);
            d.gone.notify_all();
            log(format!("{id}: ended"));
        });
        Response::ok()
    }

    /// `assign`: the device leaves the seat that has it (if any) for `to` (None: its owner's own
    /// seat). Both seats must be the requester's (or root's) and running. The device is reserved
    /// for `to` meanwhile, so no seat starting can take it.
    fn assign(
        &self,
        peer: unix::Peer,
        device: &str,
        to: Option<&str>,
    ) -> Result<(), (ErrorKind, String)> {
        let refused = |m: String| (ErrorKind::Refused, m);
        if peer.uid != 0 {
            self.is_admin(peer).map_err(refused)?;
        }
        let id = parse_device(device).ok_or_else(|| refused(format!("bad device {device:?}")))?;
        input::resolve(&self.cfg.host, &id).map_err(|e| refused(e.to_string()))?;
        let to = match to {
            Some(n) => {
                Some(seat::seat_id(n).ok_or_else(|| refused(format!("bad seat name {n:?}")))?)
            }
            None => None,
        };
        let _one = self.assigning.lock().unwrap();
        let handle = |e: &Entry| -> Result<(Arc<Live>, OwnedFd), (ErrorKind, String)> {
            if peer.uid != 0 && peer.uid != e.spec.owner {
                return Err(refused(format!(
                    "seat {} belongs to someone else",
                    e.spec.name
                )));
            }
            match &e.state {
                State::Running { control, live, .. } => Ok((
                    Arc::clone(live),
                    control
                        .try_clone()
                        .map_err(|e| (ErrorKind::Failed, e.to_string()))?,
                )),
                State::Starting => Err(refused(format!("seat {} is still starting", e.spec.name))),
            }
        };
        let (from, target) = {
            let mut seats = self.seats.lock().unwrap();
            let from = seats
                .iter()
                .find(|(_, e)| e.spec.devices.contains(&id))
                .map(|(k, _)| k.clone());
            if from == to {
                return Ok(());
            }
            let from = match from {
                Some(k) => Some((k.clone(), handle(&seats[&k])?)),
                None => None,
            };
            let target = match &to {
                Some(k) => {
                    let e = seats
                        .get_mut(k)
                        .ok_or_else(|| refused(format!("no seat {k}")))?;
                    let h = handle(e)?;
                    e.spec.devices.push(id.clone());
                    Some((k.clone(), h))
                }
                None => None,
            };
            (from, target)
        };
        let unreserve = |k: &str| {
            if let Some(e) = self.seats.lock().unwrap().get_mut(k) {
                e.spec.devices.retain(|d| *d != id);
            }
        };
        log(format!(
            "assign {}: {} -> {} (by uid {})",
            device_string(&id),
            from.as_ref().map_or("admin", |f| f.0.as_str()),
            to.as_deref().unwrap_or("admin"),
            peer.uid
        ));
        if let Some((k, (live, control))) = &from {
            let r = ask(live, control, seat::Request::GiveBack(id.clone()));
            if let Err(m) = r {
                if let Some((t, _)) = &target {
                    unreserve(t);
                }
                return Err((ErrorKind::Failed, format!("taking it off {k}: {m}")));
            }
            unreserve(k);
        }
        if let Some((k, (live, control))) = &target {
            if let Err(m) = ask(live, control, seat::Request::Take(id.clone())) {
                unreserve(k);
                return Err((
                    ErrorKind::Failed,
                    format!("giving it to {k}: {m} (it is back with its owner)"),
                ));
            }
        }
        Ok(())
    }

    pub fn policy(&self) -> Policy {
        self.policy.read().unwrap().clone()
    }

    /// Keeps the polkit rule in step with the policy's seat users (and the greeter account).
    pub fn sync_polkit(&self, policy: &Policy) {
        let Some(path) = &self.cfg.polkit_rules else {
            return;
        };
        let users: Vec<String> = policy
            .users
            .iter()
            .chain(&policy.greeter)
            .cloned()
            .collect();
        match crate::polkit::write(path, &users) {
            Ok(true) => log(format!("polkit: {} written", path.display())),
            Ok(false) => {}
            // seats still work; only the computer is less protected: say so loudly
            Err(e) => log(format!(
                "polkit: {}: {e} (seat users may suspend the computer)",
                path.display()
            )),
        }
    }

    /// `policy-edit`, for admins and root: checked, written, then applied.
    fn edit_policy(&self, peer: unix::Peer, add: bool, role: &str, name: &str) -> Response {
        if peer.uid != 0 {
            if let Err(m) = self.is_admin(peer) {
                return Response::err(ErrorKind::Refused, m);
            }
        }
        let Some(role) = Role::parse(role) else {
            return Response::err(
                ErrorKind::Refused,
                format!("unknown role {role:?} (admin, user, greeter)"),
            );
        };
        let Some(path) = &self.policy_path else {
            return Response::err(ErrorKind::Refused, "this daemon's policy is not editable");
        };
        let mut policy = self.policy.write().unwrap();
        let new = match policy.edited(role, name, add) {
            Ok(p) => p,
            Err(e) => return Response::err(ErrorKind::Refused, e.to_string()),
        };
        if let Err(e) = new.save(path) {
            return Response::err(ErrorKind::Failed, format!("{}: {e}", path.display()));
        }
        self.sync_polkit(&new);
        log(format!(
            "policy: {} {role:?} {name} (by uid {})",
            if add { "added" } else { "removed" },
            peer.uid
        ));
        *policy = new;
        Response {
            policy: Some(policy.clone()),
            ..Response::ok()
        }
    }

    /// `recover`, for root and admins; not while a seat is starting (it may be
    /// replugging its devices right now).
    fn recover_op(&self, peer: unix::Peer) -> Response {
        if peer.uid != 0 {
            if let Err(m) = self.may_provide(peer) {
                return Response::err(ErrorKind::Refused, m);
            }
        }
        let seats = self.seats.lock().unwrap();
        if seats.values().any(|e| matches!(e.state, State::Starting)) {
            return Response::err(ErrorKind::Refused, "a seat is starting: try again");
        }
        let running: Vec<String> = seats.keys().cloned().collect();
        // holding the lock: no seat starts meanwhile
        let done = self.recover_except(&running);
        Response {
            recovered: Some(done),
            ..Response::ok()
        }
    }

    fn stop(&self, peer: unix::Peer, name: &str) -> Response {
        let Some(id) = seat::seat_id(name) else {
            return Response::err(ErrorKind::Refused, format!("bad seat name {name:?}"));
        };
        let mut seats = self.seats.lock().unwrap();
        match seats.get(&id) {
            None => return Response::err(ErrorKind::Refused, format!("no seat {name}")),
            Some(e) if peer.uid != 0 && peer.uid != e.spec.owner => {
                return Response::err(
                    ErrorKind::Refused,
                    format!("seat {name} belongs to someone else"),
                );
            }
            Some(Entry {
                state: State::Starting,
                ..
            }) => {
                return Response::err(ErrorKind::Refused, format!("seat {name} is still starting"))
            }
            Some(Entry {
                state: State::Running { stop, .. },
                ..
            }) => {
                let _ = write_byte(stop);
            }
        }
        while seats.contains_key(&id) {
            seats = self.gone.wait(seats).unwrap();
        }
        Response::ok()
    }
}

/// Hands a request to a seat's thread and waits for its answer.
fn ask(live: &Live, control: &OwnedFd, req: seat::Request) -> Result<(), String> {
    let (tx, rx) = mpsc::channel();
    live.requests.lock().unwrap().push((req, tx));
    write_byte(control).map_err(|e| format!("the seat: {e}"))?;
    match rx.recv_timeout(Duration::from_secs(60)) {
        Ok(r) => r,
        Err(mpsc::RecvTimeoutError::Timeout) => Err("the seat did not answer within 60 s".into()),
        Err(mpsc::RecvTimeoutError::Disconnected) => Err("the seat ended".into()),
    }
}

fn write_byte(fd: &OwnedFd) -> io::Result<()> {
    // SAFETY: writing one byte from a live buffer to our own pipe.
    if unsafe { libc::write(fd.as_raw_fd(), b"x".as_ptr().cast(), 1) } == 1 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Defaults for the real system: the helper is installed next to the daemon.
pub fn default_config() -> Config {
    let here = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from("/opt/hyprseat/bin"));
    Config {
        host: input::Host::real(),
        hyprland: PathBuf::from("/opt/hyprseat/bin/Hyprland"),
        run_dir: PathBuf::from("/run/hyprseat"),
        session_helper: here.join("hyprseat-session"),
        pam_confdir: None,
        greeter: PathBuf::from("/usr/bin/sddm-greeter-qt6"),
        sddm: crate::greeter::SddmConfig::system(),
        polkit_rules: Some(PathBuf::from(crate::polkit::PATH)),
    }
}
