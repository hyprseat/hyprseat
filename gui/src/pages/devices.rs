//! Devices: every screen and USB device, where each is, and moving or sharing it.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use hyprseatd::api::{self, Op};

use crate::i18n::tr;
use crate::state::{self, Snapshot};
use crate::trf;
use crate::ui::{self, Page, C};

struct Devices {
    column: gtk::Box,
    query: RefCell<String>,
}

pub fn new(c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, _header, column) = ui::page(&tr("Devices"), None);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some(&tr("Find a device, a port or a seat")));
    column.append(&search);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    column.append(&body);
    let p = Rc::new(Devices {
        column: body,
        query: RefCell::new(String::new()),
    });
    {
        let (w, c2) = (Rc::downgrade(&p), c.clone());
        search.connect_search_changed(move |e| {
            if let Some(p) = w.upgrade() {
                *p.query.borrow_mut() = e.text().to_lowercase();
                p.render(&c2, &c2.snapshot());
            }
        });
    }
    ("devices", view.upcast(), p)
}

fn where_words(d: &api::Device) -> String {
    if !d.shared.is_empty() {
        let with: Vec<String> = d
            .shared
            .iter()
            .map(|w| {
                let (who, ro) = match w.strip_suffix(":ro") {
                    Some(x) => (x, true),
                    None => (w.as_str(), false),
                };
                let who = if who == "seat0" {
                    tr("your desktop")
                } else {
                    who.to_string()
                };
                if ro {
                    trf!("{who} (read only)", who = who)
                } else {
                    who
                }
            })
            .collect();
        return trf!("Shared with {who}", who = with.join(", "));
    }
    match &d.seat {
        Some(seat) => trf!("On {seat}", seat = seat),
        None if !d.selectable => tr("Kept on your desktop: your way back in"),
        None => tr("On your desktop"),
    }
}

impl Page for Devices {
    fn render(&self, c: &C, s: &Snapshot) {
        ui::empty_box(&self.column);
        if !s.reached {
            return;
        }
        let q = self.query.borrow().clone();
        let hit =
            |words: &[&str]| q.is_empty() || words.iter().any(|w| w.to_lowercase().contains(&q));

        // screens first: they are the seats' too
        let g = adw::PreferencesGroup::builder()
            .title(tr("Screens"))
            .build();
        let mut any = false;
        // yours, then the seats' by number, then the free ones
        let mut screens: Vec<&api::Output> = s
            .outputs
            .iter()
            .filter(|o| o.connected || o.seat.is_some())
            .collect();
        screens.sort_by_key(|o| match &o.seat {
            Some(seat) => (1, s.number(seat).unwrap_or(usize::MAX), o.name.clone()),
            None if s.mine(o) => (0, 0, o.name.clone()),
            None => (2, 0, o.name.clone()),
        });
        for o in screens {
            let owner = match &o.seat {
                Some(seat) => trf!("On {seat}", seat = seat),
                None if s.mine(o) => tr("On your desktop"),
                None if o.connected => tr("Free"),
                None => tr("Unplugged"),
            };
            let name = state::screen_name(o);
            if !hit(&[&name, &o.name, &owner]) {
                continue;
            }
            let mut sub = vec![o.name.clone()];
            if let Some(m) = &o.mode {
                sub.push(m.clone());
            }
            sub.push(owner);
            let r = adw::ActionRow::builder()
                .title(&name)
                .subtitle(sub.join(" · "))
                .build();
            r.add_prefix(&gtk::Image::from_icon_name("video-display-symbolic"));
            if let Some(n) = o.seat.as_deref().and_then(|x| s.number(x)) {
                r.add_prefix(&ui::chip(n));
            } else if s.mine(o) {
                r.add_prefix(&ui::chip(1));
            }
            if o.connected && o.enabled {
                let b = ui::text_button(&tr("Show"));
                b.set_tooltip_text(Some(&tr("Show whose screen it is, on it")));
                let (c2, n) = (c.clone(), o.name.clone());
                b.connect_clicked(move |_| ui::show_on(&c2, &n));
                r.add_suffix(&b);
            }
            // your desktop keeps one screen at least
            if s.mine(o) && s.outputs.iter().filter(|x| s.mine(x)).count() > 1 {
                let b = ui::text_button(&tr("Free for seats"));
                b.set_tooltip_text(Some(&tr("Take it off your desktop: a seat can have it")));
                let (c2, n) = (c.clone(), o.name.clone());
                b.connect_clicked(move |_| {
                    let n2 = n.clone();
                    ui::desktop(&c2, vec![n.clone()], true, move |c| {
                        c.toast(&trf!("{n2} is free for the seats", n2 = n2))
                    })
                });
                r.add_suffix(&b);
            } else if s.free(o) {
                let b = ui::text_button(&tr("Use on my desktop"));
                let (c2, n) = (c.clone(), o.name.clone());
                b.connect_clicked(move |_| {
                    let n2 = n.clone();
                    ui::desktop(&c2, vec![n.clone()], false, move |c| {
                        c.toast(&trf!("{n2} is on your desktop again", n2 = n2))
                    })
                });
                r.add_suffix(&b);
            }
            g.add(&r);
            any = true;
        }
        if any {
            self.column.append(&g);
        }

        // then the USB devices, by where they are: yours, each seat's, shared
        let mut groups: Vec<(String, Vec<&api::Device>)> = vec![(tr("On your desktop"), vec![])];
        for st in s.numbered() {
            groups.push((trf!("On {seat}", seat = st.seat), vec![]));
        }
        groups.push((tr("Shared"), vec![]));
        for d in &s.devices {
            let key = if !d.shared.is_empty() {
                tr("Shared")
            } else {
                match &d.seat {
                    Some(seat) => trf!("On {seat}", seat = seat),
                    None => tr("On your desktop"),
                }
            };
            let words = where_words(d);
            if !hit(&[&d.name, &d.id, &words]) {
                continue;
            }
            if let Some(g) = groups.iter_mut().find(|(k, _)| *k == key) {
                g.1.push(d);
            }
        }
        for (title, list) in groups {
            if list.is_empty() {
                continue;
            }
            let g = adw::PreferencesGroup::builder().title(&title).build();
            for d in list {
                g.add(&row(c, s, d));
            }
            self.column.append(&g);
        }
        if self.column.first_child().is_none() {
            self.column.append(&ui::placeholder(&if q.is_empty() {
                tr("No device.")
            } else {
                trf!("Nothing matches “{q}”.", q = q)
            }));
        }
    }
}

fn row(c: &C, s: &Snapshot, d: &api::Device) -> adw::ActionRow {
    let r = adw::ActionRow::builder()
        .title(if d.hub {
            trf!("{name} (USB hub)", name = d.name)
        } else {
            d.name.clone()
        })
        .subtitle(format!("{} · {}", d.id, where_words(d)))
        .build();
    if s.admin && d.selectable {
        r.add_suffix(&menu(c, s, d));
    }
    r
}

/// Move to a seat, back to your desktop, share, or end a share.
fn menu(c: &C, s: &Snapshot, d: &api::Device) -> gtk::MenuButton {
    let pop = gtk::Popover::new();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let add = |label: String, op: Op, ok: String| {
        let b = gtk::Button::with_label(&label);
        b.add_css_class("flat");
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        let (c2, pop2) = (c.clone(), pop.clone());
        let op = RefCell::new(Some(op));
        b.connect_clicked(move |_| {
            pop2.popdown();
            if let Some(op) = op.borrow_mut().take() {
                c2.act(op, ok.clone());
            }
        });
        col.append(&b);
    };
    if !d.shared.is_empty() {
        add(
            tr("Stop sharing"),
            Op::Share {
                device: d.id.clone(),
                with: vec![],
            },
            tr("Back on your desktop only"),
        );
    } else {
        if d.seat.is_some() {
            add(
                tr("Move to your desktop"),
                Op::Assign {
                    device: d.id.clone(),
                    seat: None,
                },
                tr("Moved to your desktop"),
            );
        }
        for st in s.numbered() {
            if d.seat.as_deref() == Some(st.seat.as_str()) {
                continue;
            }
            add(
                trf!("Move to {seat}", seat = st.seat),
                Op::Assign {
                    device: d.id.clone(),
                    seat: Some(st.seat.clone()),
                },
                trf!("Moved to {seat}", seat = st.seat),
            );
        }
    }
    if !s.seats.is_empty() {
        let b = gtk::Button::with_label(&tr("Share…"));
        b.add_css_class("flat");
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        let (c2, d2, pop2) = (c.clone(), d.clone(), pop.clone());
        b.connect_clicked(move |_| {
            pop2.popdown();
            share_dialog(&c2, &d2);
        });
        col.append(&b);
    }
    pop.set_child(Some(&col));
    let m = gtk::MenuButton::builder()
        .label(tr("Move…"))
        .popover(&pop)
        .valign(gtk::Align::Center)
        .build();
    m.add_css_class("flat");
    m
}

/// Share with the seats ticked, and your desktop: all of them at once, for read only if asked.
fn share_dialog(c: &C, d: &api::Device) {
    let s = c.snapshot();
    let dialog = adw::Dialog::builder()
        .title(trf!("Share {name}", name = d.name))
        .content_width(440)
        .build();
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let cancel = gtk::Button::with_label(&tr("Cancel"));
    let share = gtk::Button::with_label(&tr("Share"));
    share.add_css_class("suggested-action");
    header.pack_start(&cancel);
    header.pack_end(&share);
    view.add_top_bar(&header);
    let page = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::builder()
        .title(tr("With"))
        .description(tr(
            "Each has it at once: its files, its sound, its camera. Never its keys or buttons.",
        ))
        .build();
    let mut checks = Vec::new();
    let mine = adw::SwitchRow::builder()
        .title(tr("Your desktop"))
        .active(true)
        .build();
    mine.add_prefix(&ui::chip(1));
    g.add(&mine);
    checks.push(("seat0".to_string(), mine));
    for st in s.numbered() {
        let r = adw::SwitchRow::builder()
            .title(&st.seat)
            .active(d.seat.as_deref() == Some(st.seat.as_str()))
            .build();
        r.add_prefix(&ui::chip(s.number(&st.seat).unwrap_or(0)));
        g.add(&r);
        checks.push((st.seat.clone(), r));
    }
    page.add(&g);
    let g2 = adw::PreferencesGroup::new();
    let ro = adw::SwitchRow::builder()
        .title(tr("Read only for the seats"))
        .subtitle(tr("Its files can be opened there, not changed"))
        .build();
    g2.add(&ro);
    page.add(&g2);
    view.set_content(Some(&page));
    dialog.set_child(Some(&view));
    {
        let d = dialog.clone();
        cancel.connect_clicked(move |_| {
            d.close();
        });
    }
    {
        let (c, dl, id) = (c.clone(), dialog.clone(), d.id.clone());
        share.connect_clicked(move |_| {
            let with: Vec<String> = checks
                .iter()
                .filter(|(_, r)| r.is_active())
                .map(|(k, _)| {
                    if ro.is_active() && k != "seat0" {
                        format!("{k}:ro")
                    } else {
                        k.clone()
                    }
                })
                .collect();
            dl.close();
            if with.is_empty() {
                return;
            }
            c.act(
                Op::Share {
                    device: id.clone(),
                    with,
                },
                tr("Shared"),
            );
        });
    }
    dialog.present(Some(&c.window));
}
