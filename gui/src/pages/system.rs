//! System: is everything there, and handing back what a crash left stuck.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use hyprseatd::api::{Op, Response};

use crate::client;
use crate::i18n::tr;
use crate::state::Snapshot;
use crate::trf;
use crate::ui::{self, Page, C};

struct System {
    column: gtk::Box,
    hello: Rc<RefCell<Option<Response>>>,
}

pub fn new(_c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, _header, column) = ui::page(&tr("System"), None);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    column.append(&body);
    (
        "system",
        view.upcast(),
        Rc::new(System {
            column: body,
            hello: Rc::new(RefCell::new(None)),
        }),
    )
}

impl Page for System {
    fn render(&self, c: &C, s: &Snapshot) {
        ui::empty_box(&self.column);
        let g = adw::PreferencesGroup::builder().title(tr("Checks")).build();
        let check = |title: &str, ok: bool, yes: &str, no: &str| {
            let r = adw::ActionRow::builder()
                .title(title)
                .subtitle(if ok { yes } else { no })
                .build();
            let i = gtk::Image::from_icon_name(if ok {
                "object-select-symbolic"
            } else {
                "dialog-warning-symbolic"
            });
            if !ok {
                i.add_css_class("warning");
            }
            r.add_suffix(&i);
            r
        };
        let hello = self.hello.borrow().clone();
        let version = hello
            .as_ref()
            .and_then(|h| h.daemon.clone())
            .map(|v| trf!("Running, version {v}", v = v))
            .unwrap_or_else(|| tr("Running"));
        g.add(&check(
            &tr("Hyprseat’s service"),
            s.reached,
            &version,
            &ui::sentence(
                s.error
                    .as_deref()
                    .map(String::from)
                    .unwrap_or_else(|| tr("Not running"))
                    .as_str(),
            ),
        ));
        if s.reached && s.admin {
            let lends = hello.as_ref().and_then(|h| h.provider).unwrap_or(false);
            let r = check(
                &tr("Your session lends screens"),
                lends,
                &tr("Seats can start on the screens you free"),
                &tr("Seats can’t have a screen until it does"),
            );
            if !lends {
                let b = ui::text_button(&tr("Start"));
                b.set_tooltip_text(Some(&tr(
                    "Lend screens from this session (and from now on, with it)",
                )));
                let c2 = c.clone();
                b.connect_clicked(move |b| {
                    b.set_sensitive(false);
                    match start_lending() {
                        Ok(()) => c2.toast(&tr("Your session lends screens now")),
                        Err(e) => c2.toast(&ui::sentence(&e)),
                    }
                    // the service hears it in a moment
                    let c3 = c2.clone();
                    glib::timeout_add_local_once(std::time::Duration::from_secs(1), move || {
                        c3.render()
                    });
                });
                r.add_suffix(&b);
            }
            g.add(&r);
            // while nobody is signed in to the desktop, the login screen lends (Settings)
            if let Some(on) = s.login_screen {
                g.add(&check(
                    &tr("The login screen lends screens"),
                    on,
                    &tr("Seats keep their screens while nobody is signed in to this computer"),
                    &tr("Seats go dark while nobody is signed in: Settings, The login screen lends screens"),
                ));
            }
        }
        let stuck = s
            .outputs
            .iter()
            .filter(|o| o.seat.is_some() && !o.connected)
            .count();
        if s.reached && stuck > 0 {
            g.add(&check(
                &tr("Screens"),
                false,
                "",
                &trf!(
                    "{stuck} of the seats’ screens unplugged or off",
                    stuck = stuck
                ),
            ));
        }
        self.column.append(&g);

        if s.reached && s.admin {
            let g = adw::PreferencesGroup::builder()
                .title(tr("Something stuck?"))
                .description(
                    tr("A keyboard or port stopped working? This hands back anything left stuck after a crash. Running seats are not touched."),
                )
                .build();
            let b = gtk::Button::with_label(&tr("Unstick devices"));
            b.set_halign(gtk::Align::Start);
            b.add_css_class("pill");
            let c2 = c.clone();
            b.connect_clicked(move |_| {
                c2.run(Op::Recover, |c, r| {
                    match r.recovered.unwrap_or_default().as_slice() {
                        [] => c.toast(&tr("Nothing was stuck")),
                        list => c.toast(&trf!("Handed back: {list}", list = list.join(", "))),
                    }
                });
            });
            let holder = gtk::Box::new(gtk::Orientation::Vertical, 0);
            holder.set_margin_top(6);
            holder.append(&b);
            g.add(&holder);
            self.column.append(&g);
        }

        // the service's version and whether this session lends screens: asked again each render
        let (cell, c2) = (self.hello.clone(), c.clone());
        let before = hello.as_ref().map(|h| (h.daemon.clone(), h.provider));
        glib::spawn_future_local(async move {
            let h = client::ask(Op::Hello).await.ok();
            let after = h.as_ref().map(|h| (h.daemon.clone(), h.provider));
            *cell.borrow_mut() = h;
            if after != before {
                c2.render();
            }
        });
    }
}

/// Starts lending this session's screens: the user service (`hyprseat-provide`, enabled so that
/// it comes with the next sessions too) when it is installed, or `hyprseat provide` by itself.
fn start_lending() -> Result<(), String> {
    let systemctl = |args: &[&str]| {
        std::process::Command::new("systemctl")
            .arg("--user")
            .args(args)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .map(|s| s.success())
            .unwrap_or(false)
    };
    // the user service speaks to the system's service: not when the app was given another
    if std::env::var_os("HYPRSEAT_SOCKET").is_none()
        && systemctl(&["start", "hyprseat-provide.service"])
    {
        systemctl(&["enable", "hyprseat-provide.service"]);
        return Ok(());
    }
    // next to the app, or on PATH
    let cli = std::env::current_exe()
        .ok()
        .and_then(|p| Some(p.parent()?.join("hyprseat")))
        .filter(|p| p.exists())
        .unwrap_or_else(|| "hyprseat".into());
    use std::os::unix::process::CommandExt;
    let mut c = std::process::Command::new(&cli);
    // the service the app speaks to
    if let Some(sock) = std::env::var_os("HYPRSEAT_SOCKET") {
        c.arg("--socket").arg(sock);
    }
    c.arg("provide")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    // SAFETY: setsid is async-signal-safe; it outlives the app, until the session ends
    unsafe {
        c.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    let mut child = c.spawn().map_err(|e| format!("{}: {e}", cli.display()))?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
