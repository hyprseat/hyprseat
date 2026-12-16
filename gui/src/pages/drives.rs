//! Drives: the sticks and disks the service has mounted, who has each, and ejecting yours.

use std::rc::Rc;

use adw::prelude::*;
use gtk::glib;
use hyprseatd::api::{self, Op};

use crate::client;
use crate::i18n::tr;
use crate::state::Snapshot;
use crate::trf;
use crate::ui::{self, Page, C};

struct Drives {
    column: gtk::Box,
}

pub fn new(_c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, _header, column) = ui::page(&tr("Drives"), None);
    let note = gtk::Label::new(Some(&tr("Safe to unplug once nobody has it open.")));
    note.add_css_class("dim-label");
    note.set_xalign(0.0);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    column.append(&body);
    column.append(&note);
    ("drives", view.upcast(), Rc::new(Drives { column: body }))
}

impl Page for Drives {
    fn render(&self, c: &C, s: &Snapshot) {
        ui::empty_box(&self.column);
        if !s.reached {
            return;
        }
        if s.media.is_empty() {
            self.column.append(&ui::placeholder(&tr(
                "No stick or disk is plugged into a seat or shared.",
            )));
        }
        for m in &s.media {
            let name = s
                .device(&m.device)
                .map(|d| d.name.clone())
                .unwrap_or_default();
            let label = if m.label.is_empty() { &m.dev } else { &m.label };
            let fs = m.fstype.to_uppercase();
            let g = adw::PreferencesGroup::builder()
                .title(label)
                .description(
                    [name.as_str(), fs.as_str(), m.device.as_str()]
                        .iter()
                        .filter(|x| !x.is_empty())
                        .copied()
                        .collect::<Vec<_>>()
                        .join(" · "),
                )
                .build();
            if m.doors.iter().any(|d| d.user == s.me) {
                let b = ui::text_button(&tr("Eject for me"));
                let (c2, m2) = (c.clone(), m.clone());
                b.connect_clicked(move |_| eject(&c2, &m2, false));
                g.set_header_suffix(Some(&b));
            }
            for d in &m.doors {
                let seat = s
                    .seats
                    .iter()
                    .find(|x| ui::person(&x.user) == Some(d.user.as_str()));
                let r = adw::ActionRow::builder()
                    .title(if d.user == s.me {
                        trf!("{user} (you)", user = d.user)
                    } else {
                        d.user.clone()
                    })
                    .subtitle(&d.path)
                    .build();
                match seat {
                    Some(st) => r.add_prefix(&ui::chip(s.number(&st.seat).unwrap_or(0))),
                    None => r.add_prefix(&ui::chip(1)),
                }
                let how = gtk::Label::new(Some(&if d.readonly {
                    tr("Read only")
                } else {
                    tr("Read, write")
                }));
                how.add_css_class("dim-label");
                r.add_suffix(&how);
                g.add(&r);
            }
            if m.doors.is_empty() {
                g.add(
                    &adw::ActionRow::builder()
                        .title(tr("Nobody has it open now"))
                        .build(),
                );
            }
            self.column.append(&g);
        }
    }
}

/// Ejects the caller's side; if programs keep it busy, names them and offers to eject anyway.
fn eject(c: &C, m: &api::Media, force: bool) {
    let (c, m) = (c.clone(), m.clone());
    let label = if m.label.is_empty() {
        m.dev.clone()
    } else {
        m.label.clone()
    };
    glib::spawn_future_local(async move {
        let r = client::ask_raw(Op::Eject {
            device: m.device.clone(),
            force,
            user: None,
            wait: false,
        })
        .await;
        match r {
            Ok(r) if r.ok => {
                let text = if r.unplug.unwrap_or_default().is_empty() {
                    trf!(
                        "{label} closed for you; others still have it",
                        label = label
                    )
                } else {
                    trf!("{label} can be unplugged", label = label)
                };
                let t = adw::Toast::new(&text);
                t.set_button_label(Some(&tr("Open again")));
                let (c2, dev) = (c.clone(), m.device.clone());
                t.connect_button_clicked(move |_| {
                    c2.act(
                        Op::Mount {
                            device: dev.clone(),
                        },
                        tr("Open again"),
                    );
                });
                c.toasts.add_toast(t);
            }
            Ok(r) if !r.busy.clone().unwrap_or_default().is_empty() => {
                let who = r.busy.unwrap_or_default();
                let m2 = m.clone();
                c.confirm(
                    &trf!("{label} is in use", label = label),
                    &trf!(
                        "Open in {apps}. Close it first, or eject anyway: whatever is not saved there is lost.",
                        apps = who.join(", ")
                    ),
                    &tr("Eject anyway"),
                    true,
                    move |c| eject(c, &m2, true),
                );
            }
            Ok(r) => c.toast(&ui::sentence(
                &r.error.map(|e| e.message).unwrap_or_default(),
            )),
            Err(e) => c.toast(&ui::sentence(&e)),
        }
        c.refresh();
    });
}
