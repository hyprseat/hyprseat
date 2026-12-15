//! System: is everything there, and handing back what a crash left stuck.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use hyprseatd::api::{Op, Response};

use crate::client;
use crate::state::Snapshot;
use crate::ui::{self, Page, C};

struct System {
    column: gtk::Box,
    hello: Rc<RefCell<Option<Response>>>,
}

pub fn new(_c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, _header, column) = ui::page("System", None);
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
        let g = adw::PreferencesGroup::builder().title("Checks").build();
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
            .map(|v| format!("Running, version {v}"))
            .unwrap_or_else(|| "Running".into());
        g.add(&check(
            "Hyprseat’s service",
            s.reached,
            &version,
            &ui::sentence(s.error.as_deref().unwrap_or("Not running")),
        ));
        if s.reached && s.admin {
            let lends = hello.as_ref().and_then(|h| h.provider).unwrap_or(false);
            g.add(&check(
                "Your session lends screens",
                lends,
                "Seats can start on the screens you free",
                "Add exec-once = hyprseat provide to your Hyprland config, then log in again",
            ));
        }
        let stuck = s
            .outputs
            .iter()
            .filter(|o| o.seat.is_some() && !o.connected)
            .count();
        if s.reached && stuck > 0 {
            g.add(&check(
                "Screens",
                false,
                "",
                &format!("{stuck} of the seats’ screens unplugged or off"),
            ));
        }
        self.column.append(&g);

        if s.reached && s.admin {
            let g = adw::PreferencesGroup::builder()
                .title("Something stuck?")
                .description(
                    "A keyboard or port stopped working? This hands back anything left stuck after a crash. Running seats are not touched.",
                )
                .build();
            let b = gtk::Button::with_label("Unstick devices");
            b.set_halign(gtk::Align::Start);
            b.add_css_class("pill");
            let c2 = c.clone();
            b.connect_clicked(move |_| {
                c2.run(Op::Recover, |c, r| {
                    match r.recovered.unwrap_or_default().as_slice() {
                        [] => c.toast("Nothing was stuck"),
                        list => c.toast(&format!("Handed back: {}", list.join(", "))),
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
