//! One seat: its screens, its devices, who sits there; giving devices back, adding them, stopping it.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use hyprseatd::api::{self, Op};

use crate::i18n::tr;
use crate::state::{self, Snapshot};
use crate::trf;
use crate::ui::{self, Page, C};

struct Detail {
    seat: String,
    dialog: adw::Dialog,
    page: adw::PreferencesPage,
    groups: RefCell<Vec<adw::PreferencesGroup>>,
    /// Restart and Stop: for admins.
    stop: gtk::Widget,
}

pub fn open(c: &C, seat: &str) {
    let dialog = adw::Dialog::builder()
        .title(seat)
        .content_width(560)
        .content_height(620)
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    let page = adw::PreferencesPage::new();
    view.set_content(Some(&page));
    let stop = gtk::Button::with_label(&tr("Stop seat…"));
    stop.add_css_class("destructive-action");
    stop.add_css_class("pill");
    let restart = gtk::Button::with_label(&tr("Restart…"));
    restart.add_css_class("pill");
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bar.set_halign(gtk::Align::Center);
    bar.set_margin_top(6);
    bar.set_margin_bottom(18);
    bar.append(&restart);
    bar.append(&stop);
    view.add_bottom_bar(&bar);
    dialog.set_child(Some(&view));

    let d = Rc::new(Detail {
        seat: seat.to_string(),
        dialog: dialog.clone(),
        page,
        groups: RefCell::new(Vec::new()),
        stop: bar.clone().upcast(),
    });
    {
        let (c2, w) = (c.clone(), Rc::downgrade(&d));
        restart.connect_clicked(move |_| {
            let Some(d) = w.upgrade() else { return };
            let s = c2.snapshot();
            if let Some(st) = s.seats.iter().find(|x| x.seat == d.seat) {
                d.dialog.close();
                self::restart(&c2, st);
            }
        });
    }
    {
        let (c2, w) = (c.clone(), Rc::downgrade(&d));
        stop.connect_clicked(move |_| {
            let Some(d) = w.upgrade() else { return };
            let s = c2.snapshot();
            if let Some(st) = s.seats.iter().find(|x| x.seat == d.seat) {
                stop_then(&c2, st, Some(d.dialog.clone()));
            }
        });
    }
    let as_page: Rc<dyn Page> = d.clone();
    c.pages.borrow_mut().push(as_page.clone());
    {
        let (c2, weak): (C, Weak<dyn Page>) = (c.clone(), Rc::downgrade(&as_page));
        dialog.connect_closed(move |_| {
            if let Some(p) = weak.upgrade() {
                c2.pages.borrow_mut().retain(|x| !Rc::ptr_eq(x, &p));
            }
        });
    }
    d.render(c, &c.snapshot());
    dialog.present(Some(&c.window));
}

impl Page for Detail {
    fn render(&self, c: &C, s: &Snapshot) {
        let Some(st) = s.seats.iter().find(|x| x.seat == self.seat) else {
            // stopped meanwhile
            self.dialog.close();
            return;
        };
        for g in self.groups.borrow_mut().drain(..) {
            self.page.remove(&g);
        }
        self.stop.set_visible(s.admin);
        let n = s.number(&st.seat).unwrap_or(0);

        let who = adw::PreferencesGroup::new();
        let row = adw::ActionRow::builder()
            .title(
                ui::person(&st.user)
                    .map(String::from)
                    .unwrap_or_else(|| tr("Nobody signed in")),
            )
            .subtitle(ui::state_words(&st.state, &st.user).0)
            .build();
        row.add_prefix(&ui::chip(n));
        who.add(&row);

        let screens = adw::PreferencesGroup::builder()
            .title(tr("Screens"))
            .build();
        for name in &st.outputs {
            let o = s.output(name);
            let r = adw::ActionRow::builder()
                .title(o.map(state::screen_name).unwrap_or_else(|| name.clone()))
                .subtitle(match o {
                    Some(o) if o.connected => match &o.mode {
                        Some(m) => trf!("{name} · {m}", name = name, m = m),
                        None => name.clone(),
                    },
                    _ => trf!(
                        "{name} · unplugged or off; the seat takes it when it is on",
                        name = name
                    ),
                })
                .build();
            if o.is_some_and(|o| o.connected) && st.state != "waiting" {
                let b = ui::text_button(&tr("Show"));
                b.set_tooltip_text(Some(&tr("Show the seat's name on this screen")));
                let (c2, name) = (c.clone(), name.clone());
                b.connect_clicked(move |_| ui::show_on(&c2, &name));
                r.add_suffix(&b);
            }
            screens.add(&r);
        }

        let devices = adw::PreferencesGroup::builder()
            .title(tr("Devices"))
            .build();
        if s.admin {
            devices.set_header_suffix(Some(&add_menu(c, s, &st.seat)));
        }
        if st.devices.is_empty() {
            devices.add(&adw::ActionRow::builder().title(tr("None")).build());
        }
        for id in &st.devices {
            let r = adw::ActionRow::builder()
                .title(state::devices_in_words(s, std::slice::from_ref(id)))
                .subtitle(id)
                .build();
            if s.admin {
                let b = ui::text_button(&tr("Give back"));
                b.set_tooltip_text(Some(&tr("Back to your desktop, at once")));
                let (c2, id) = (c.clone(), id.clone());
                b.connect_clicked(move |_| {
                    c2.act(
                        Op::Assign {
                            device: id.clone(),
                            seat: None,
                        },
                        tr("Given back to your desktop"),
                    )
                });
                r.add_suffix(&b);
            }
            devices.add(&r);
        }

        let mut gs = self.groups.borrow_mut();
        for g in [who, screens, devices] {
            self.page.add(&g);
            gs.push(g);
        }
    }
}

/// "Add…": the devices on your desktop that a seat may take.
fn add_menu(c: &C, s: &Snapshot, seat: &str) -> gtk::MenuButton {
    let pop = gtk::Popover::new();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let mine: Vec<&api::Device> = s
        .devices
        .iter()
        .filter(|d| d.seat.is_none() && d.shared.is_empty() && d.selectable)
        .collect();
    if mine.is_empty() {
        col.append(&ui::placeholder(&tr("Nothing on your desktop can move.")));
    }
    for d in mine {
        let b = gtk::Button::with_label(&format!("{} · {}", d.name, d.id));
        b.add_css_class("flat");
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        let (c2, id, seat, pop2) = (c.clone(), d.id.clone(), seat.to_string(), pop.clone());
        b.connect_clicked(move |_| {
            pop2.popdown();
            c2.act(
                Op::Assign {
                    device: id.clone(),
                    seat: Some(seat.clone()),
                },
                trf!("Moved to {seat}", seat = seat),
            );
        });
        col.append(&b);
    }
    pop.set_child(Some(&col));
    let m = gtk::MenuButton::builder()
        .label(tr("Add…"))
        .popover(&pop)
        .valign(gtk::Align::Center)
        .build();
    m.add_css_class("flat");
    m
}

/// Asks, then stops the seat.
pub fn stop(c: &C, st: &api::SeatStatus) {
    stop_then(c, st, None);
}

fn stop_then(c: &C, st: &api::SeatStatus, close: Option<adw::Dialog>) {
    let body = match ui::person(&st.user) {
        Some(p) => trf!("{p}’s desktop closes, and what is not saved there is lost. Its devices come back to you; its screens stay free.", p = p),
        None => tr("The login screen goes away. Its devices come back to you; its screens stay free."),
    };
    let st = st.clone();
    let seat = st.seat.clone();
    c.confirm(
        &trf!("Stop {seat}?", seat = seat),
        &body,
        "Stop",
        true,
        move |c| {
            if let Some(d) = close {
                d.close();
            }
            c.run(
                Op::Stop {
                    seat: seat.clone(),
                    grace: None,
                },
                move |c, _| {
                    crate::recent::remember(&st, true);
                    ui::stopped(c, &seat, st.outputs.clone())
                },
            );
        },
    );
}

/// Asks, then stops the seat and starts it again as it was: for a desktop that hangs.
pub fn restart(c: &C, st: &api::SeatStatus) {
    let body = match ui::person(&st.user) {
        Some(p) => {
            trf!(
                "{p}’s desktop closes and opens again; what is not saved there is lost.",
                p = p
            )
        }
        None => tr("The login screen starts again."),
    };
    let st = st.clone();
    c.confirm(
        &trf!("Restart {seat}?", seat = st.seat),
        &body,
        &tr("Restart"),
        true,
        move |c| {
            let c2 = c.clone();
            c.run(
                Op::Stop {
                    grace: None,
                    seat: st.seat.clone(),
                },
                move |_, _| ui::start_again(&c2, &st),
            );
        },
    );
}
