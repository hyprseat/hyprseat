//! The panel of whoever sits at a seat (`hyprseat-app --panel`, in their own session): their
//! sticks (Open, Eject, Mount again), what is shared with them, what their seat has. It keeps
//! running, hidden, and shows itself when a stick of theirs comes in or when it is started again.
//! `background`: started hidden (with the session).

use std::cell::RefCell;
use std::collections::BTreeSet;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hyprseatd::api::{self, Op};

use crate::client;
use crate::i18n::{tr, trn};
use crate::state::{self, Snapshot};
use crate::trf;
use crate::ui;

const APP_ID: &str = "io.github.hyprseat.Hyprseat.Panel";

struct Panel {
    window: adw::ApplicationWindow,
    title: adw::WindowTitle,
    page: adw::PreferencesPage,
    /// Lock and Sign out: at a seat (your own desktop has its own ways).
    actions: gtk::Box,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
    toasts: adw::ToastOverlay,
    snap: RefCell<Rc<Snapshot>>,
    /// The doors seen last time: a new one is a stick just plugged in.
    seen: RefCell<Option<BTreeSet<String>>>,
    /// Just plugged in, until the panel is closed.
    fresh: RefCell<Option<api::Media>>,
    /// Ejected by us, still on the seat: Mount opens them again.
    ejected: RefCell<Vec<(String, String)>>,
    /// The programs that kept a stick busy, by device.
    busy: RefCell<Option<(String, Vec<String>)>>,
}

pub fn run(background: bool) -> glib::ExitCode {
    let app = adw::Application::builder().application_id(APP_ID).build();
    let panel: Rc<RefCell<Option<Rc<Panel>>>> = Rc::new(RefCell::new(None));
    app.connect_activate(move |app| {
        if let Some(p) = panel.borrow().as_ref() {
            // asked for again (a key, a click on a bar): shown
            p.window.present();
            return;
        }
        let p = build(app, !background);
        *panel.borrow_mut() = Some(p);
    });
    app.run_with_args::<&str>(&[])
}

fn build(app: &adw::Application, show: bool) -> Rc<Panel> {
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(tr("Hyprseat"))
        .default_width(380)
        .default_height(560)
        .hide_on_close(true)
        .build();
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let title = adw::WindowTitle::new(&tr("Your seat"), "");
    header.set_title_widget(Some(&title));
    view.add_top_bar(&header);
    let page = adw::PreferencesPage::new();
    view.set_content(Some(&page));
    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    actions.set_halign(gtk::Align::Center);
    actions.set_margin_top(6);
    actions.set_margin_bottom(12);
    let lock = gtk::Button::with_label(&tr("Lock"));
    lock.add_css_class("pill");
    let out = gtk::Button::with_label(&tr("Sign out…"));
    out.add_css_class("pill");
    actions.append(&lock);
    actions.append(&out);
    actions.set_visible(false);
    view.add_bottom_bar(&actions);
    let toasts = adw::ToastOverlay::new();
    toasts.set_child(Some(&view));
    window.set_content(Some(&toasts));
    // kept running while hidden: the next stick shows it again
    let hold = app.hold();
    std::mem::forget(hold);

    let p = Rc::new(Panel {
        window: window.clone(),
        title,
        page,
        actions,
        groups: RefCell::new(Vec::new()),
        toasts,
        snap: RefCell::new(Rc::new(Snapshot::default())),
        seen: RefCell::new(None),
        fresh: RefCell::new(None),
        ejected: RefCell::new(Vec::new()),
        busy: RefCell::new(None),
    });
    {
        let w = Rc::downgrade(&p);
        window.connect_hide(move |_| {
            if let Some(p) = w.upgrade() {
                p.fresh.borrow_mut().take();
                p.busy.borrow_mut().take();
            }
        });
    }
    {
        let w = Rc::downgrade(&p);
        lock.connect_clicked(move |_| {
            let Some(p) = w.upgrade() else { return };
            p.window.set_visible(false);
            if let Err(e) = hyprseatd::desktop::lock() {
                p.window.present();
                p.toast(&ui::sentence(&e));
            }
        });
    }
    {
        let w = Rc::downgrade(&p);
        out.connect_clicked(move |_| {
            let Some(p) = w.upgrade() else { return };
            let d = adw::AlertDialog::new(
                Some(&tr("Sign out?")),
                Some(&tr("What is not saved is lost. The seat shows the login screen again, for the next person.")),
            );
            d.add_response("cancel", &tr("Cancel"));
            d.add_response("out", &tr("Sign out"));
            d.set_response_appearance("out", adw::ResponseAppearance::Destructive);
            d.set_default_response(Some("cancel"));
            let w2 = Rc::downgrade(&p);
            d.connect_response(None, move |_, r| {
                if r != "out" {
                    return;
                }
                if let Some(p) = w2.upgrade() {
                    if let Err(e) = hyprseatd::desktop::sign_out() {
                        p.toast(&ui::sentence(&e));
                    }
                }
            });
            d.present(Some(&p.window));
        });
    }
    let events = client::watch();
    {
        let w = Rc::downgrade(&p);
        glib::spawn_future_local(async move {
            while events.recv().await.is_ok() {
                glib::timeout_future(std::time::Duration::from_millis(80)).await;
                while events.try_recv().is_ok() {}
                match w.upgrade() {
                    Some(p) => p.refresh(),
                    None => return,
                }
            }
        });
    }
    p.refresh();
    if show {
        window.present();
    }
    p
}

/// The seat whose user `me` is (None: their own desktop, `seat0`).
fn my_seat(s: &Snapshot) -> Option<&api::SeatStatus> {
    s.seats
        .iter()
        .find(|x| ui::person(&x.user) == Some(s.me.as_str()))
}

impl Panel {
    fn refresh(self: &Rc<Self>) {
        let p = self.clone();
        glib::spawn_future_local(async move {
            let s = gio::spawn_blocking(state::load).await.unwrap_or_default();
            p.landed(Rc::new(s));
        });
    }

    fn landed(self: &Rc<Self>, s: Rc<Snapshot>) {
        let mine: Vec<&api::Media> = s
            .media
            .iter()
            .filter(|m| m.doors.iter().any(|d| d.user == s.me))
            .collect();
        let doors: BTreeSet<String> = mine.iter().map(|m| m.device.clone()).collect();
        let before = self.seen.borrow_mut().replace(doors.clone());
        if let Some(before) = before {
            if let Some(new) = mine.iter().find(|m| !before.contains(&m.device)) {
                // a stick of ours came in: say so, and show ourselves
                self.ejected.borrow_mut().retain(|(d, _)| *d != new.device);
                *self.fresh.borrow_mut() = Some((*new).clone());
                self.window.present();
            }
        }
        // ejected sticks no longer on the seat (or shared with it) are gone for good
        let seat = my_seat(&s).map(|x| x.seat.clone());
        self.ejected.borrow_mut().retain(|(id, _)| {
            s.device(id).is_some_and(|d| {
                d.seat == seat || d.shared.iter().any(|w| ours(w, seat.as_deref()))
            })
        });
        *self.snap.borrow_mut() = s;
        self.render();
    }

    fn render(self: &Rc<Self>) {
        let s = self.snap.borrow().clone();
        for g in self.groups.borrow_mut().drain(..) {
            self.page.remove(&g);
        }
        let mut groups = Vec::new();
        if !s.reached {
            let g = adw::PreferencesGroup::new();
            g.add(
                &adw::ActionRow::builder()
                    .title(tr("Hyprseat’s service is not running"))
                    .subtitle(ui::sentence(s.error.as_deref().unwrap_or("")))
                    .build(),
            );
            groups.push(g);
            self.set(groups);
            return;
        }
        let seat = my_seat(&s);
        self.actions.set_visible(seat.is_some());
        match seat {
            Some(st) => self.title.set_title(&st.seat),
            None => self.title.set_title(&tr("Your desktop")),
        }
        self.title.set_subtitle(&s.me);

        if let Some(m) = self.fresh.borrow().clone() {
            let shared = s.device(&m.device).is_some_and(|d| !d.shared.is_empty());
            let g = adw::PreferencesGroup::new();
            let r = adw::ActionRow::builder()
                .title(tr("USB stick plugged in"))
                .subtitle(if shared {
                    tr("Shared with you: the others it is shared with see it too")
                } else {
                    tr("Yours, nobody else sees it")
                })
                .build();
            r.add_prefix(&gtk::Image::from_icon_name(
                "drive-removable-media-symbolic",
            ));
            if let Some(d) = m.doors.iter().find(|d| d.user == s.me) {
                r.add_suffix(&open_button(&d.path, true));
            }
            g.add(&r);
            groups.push(g);
        }

        let g = adw::PreferencesGroup::builder().title(tr("Drives")).build();
        let mut any = false;
        for m in &s.media {
            let Some(door) = m.doors.iter().find(|d| d.user == s.me) else {
                continue;
            };
            any = true;
            let label = if m.label.is_empty() { &m.dev } else { &m.label };
            let others = m.doors.len() - 1;
            let r = adw::ActionRow::builder()
                .title(label)
                .subtitle(match (door.readonly, others) {
                    (true, 0) => tr("Read only"),
                    (false, 0) => door.path.clone(),
                    (true, n) => trn(
                        "Read only · also open on {n} other seat",
                        "Read only · also open on {n} other seats",
                        n,
                    ),
                    (false, n) => trn(
                        "Also open on {n} other seat",
                        "Also open on {n} other seats",
                        n,
                    ),
                })
                .build();
            r.add_prefix(&gtk::Image::from_icon_name(
                "drive-removable-media-symbolic",
            ));
            r.add_suffix(&open_button(&door.path, false));
            let eject = ui::text_button(&tr("Eject"));
            {
                let (w, dev, label) = (Rc::downgrade(self), m.device.clone(), label.clone());
                eject.connect_clicked(move |_| {
                    if let Some(p) = w.upgrade() {
                        p.eject(&dev, &label, false);
                    }
                });
            }
            r.add_suffix(&eject);
            g.add(&r);
            if let Some((dev, who)) = self.busy.borrow().clone() {
                if dev == m.device {
                    let b = adw::ActionRow::builder()
                        .title(trf!("Open in {apps}", apps = who.join(", ")))
                        .subtitle(tr("Close it, or force: what is not saved there is lost."))
                        .build();
                    let force = ui::text_button(&tr("Force eject"));
                    force.add_css_class("destructive-action");
                    let (w, dev, label) = (Rc::downgrade(self), m.device.clone(), label.clone());
                    force.connect_clicked(move |_| {
                        if let Some(p) = w.upgrade() {
                            p.eject(&dev, &label, true);
                        }
                    });
                    b.add_suffix(&force);
                    g.add(&b);
                }
            }
        }
        for (dev, label) in self.ejected.borrow().iter() {
            any = true;
            let r = adw::ActionRow::builder()
                .title(label)
                .subtitle(tr("Closed for you: unplug it, or mount it again"))
                .build();
            r.add_prefix(&gtk::Image::from_icon_name("media-eject-symbolic"));
            let b = ui::text_button(&tr("Mount"));
            let (w, dev) = (Rc::downgrade(self), dev.clone());
            b.connect_clicked(move |_| {
                if let Some(p) = w.upgrade() {
                    p.mount(&dev);
                }
            });
            r.add_suffix(&b);
            g.add(&r);
        }
        if !any {
            g.add(
                &adw::ActionRow::builder()
                    .title(tr("No stick plugged in"))
                    .build(),
            );
        }
        groups.push(g);

        let name = seat.map(|x| x.seat.as_str());
        let shared: Vec<&api::Device> = s
            .devices
            .iter()
            .filter(|d| d.shared.iter().any(|w| ours(w, name)))
            .collect();
        if !shared.is_empty() {
            let g = adw::PreferencesGroup::builder()
                .title(tr("Shared with you"))
                .build();
            for d in shared {
                let n = d.shared.len() - 1;
                g.add(
                    &adw::ActionRow::builder()
                        .title(&d.name)
                        .subtitle(if n == 0 {
                            tr("Only you")
                        } else {
                            trn("Also on {n} other seat", "Also on {n} other seats", n)
                        })
                        .build(),
                );
            }
            groups.push(g);
        }

        if let Some(st) = seat {
            let g = adw::PreferencesGroup::builder()
                .title(tr("This seat"))
                .build();
            for id in &st.devices {
                g.add(
                    &adw::ActionRow::builder()
                        .title(state::devices_in_words(&s, std::slice::from_ref(id)))
                        .subtitle(trf!(
                            "port {port}",
                            port = id.split(':').next().unwrap_or("")
                        ))
                        .build(),
                );
            }
            for o in &st.outputs {
                if let Some(out) = s.output(o) {
                    g.add(
                        &adw::ActionRow::builder()
                            .title(state::screen_name(out))
                            .subtitle(o)
                            .build(),
                    );
                }
            }
            groups.push(g);
        }
        self.set(groups);
    }

    fn set(&self, groups: Vec<adw::PreferencesGroup>) {
        for g in &groups {
            self.page.add(g);
        }
        *self.groups.borrow_mut() = groups;
    }

    fn toast(&self, text: &str) {
        self.toasts.add_toast(adw::Toast::new(text));
    }

    fn eject(self: &Rc<Self>, dev: &str, label: &str, force: bool) {
        let (p, dev, label) = (self.clone(), dev.to_string(), label.to_string());
        glib::spawn_future_local(async move {
            match client::ask_raw(Op::Eject {
                device: dev.clone(),
                force,
            })
            .await
            {
                Ok(r) if r.ok => {
                    p.busy.borrow_mut().take();
                    p.ejected.borrow_mut().push((dev.clone(), label.clone()));
                    p.toast(&if r.unplug.unwrap_or_default().is_empty() {
                        trf!("{label} closed for you. Another seat still has it open: leave it plugged in.", label = label)
                    } else {
                        trf!("{label} can be unplugged", label = label)
                    });
                }
                Ok(r) if r.busy.as_ref().is_some_and(|b| !b.is_empty()) => {
                    *p.busy.borrow_mut() = Some((dev.clone(), r.busy.unwrap_or_default()));
                }
                Ok(r) => p.toast(&ui::sentence(
                    &r.error.map(|e| e.message).unwrap_or_default(),
                )),
                Err(e) => p.toast(&ui::sentence(&e)),
            }
            p.refresh();
        });
    }

    fn mount(self: &Rc<Self>, dev: &str) {
        let (p, dev) = (self.clone(), dev.to_string());
        glib::spawn_future_local(async move {
            match client::ask(Op::Mount {
                device: dev.clone(),
            })
            .await
            {
                Ok(_) => {
                    p.ejected.borrow_mut().retain(|(d, _)| *d != dev);
                    // not news: we opened it ourselves
                    if let Some(seen) = p.seen.borrow_mut().as_mut() {
                        seen.insert(dev.clone());
                    }
                }
                Err(e) => p.toast(&ui::sentence(&e)),
            }
            p.refresh();
        });
    }
}

/// Whether a share's entry (`seat`, `seat:ro`, `seat0`) is ours.
fn ours(entry: &str, seat: Option<&str>) -> bool {
    let who = entry.strip_suffix(":ro").unwrap_or(entry);
    who == seat.unwrap_or("seat0")
}

/// Opens a folder in the user's file manager.
fn open_button(path: &str, suggested: bool) -> gtk::Button {
    let b = if suggested {
        let b = ui::text_button(&tr("Open"));
        b.add_css_class("suggested-action");
        b
    } else {
        ui::icon_button("folder-open-symbolic", &tr("Open"))
    };
    let uri = gio::File::for_path(path).uri();
    b.connect_clicked(move |b| {
        let ctx = b.display().app_launch_context();
        if let Err(e) = gio::AppInfo::launch_default_for_uri(&uri, Some(&ctx)) {
            eprintln!("hyprseat-app: open {uri}: {e}");
        }
    });
    b
}

#[cfg(test)]
mod tests {
    use super::ours;

    #[test]
    fn shares_are_ours_by_seat() {
        assert!(ours("tv", Some("tv")));
        assert!(ours("tv:ro", Some("tv")));
        assert!(!ours("tvx", Some("tv")));
        assert!(ours("seat0", None));
        assert!(ours("seat0:ro", None));
        assert!(!ours("tv", None));
    }
}
