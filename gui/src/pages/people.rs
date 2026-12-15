//! People: who manages Hyprseat, who may sit at a seat, the login screens' account.

use std::rc::Rc;

use adw::prelude::*;
use hyprseatd::api::Op;

use crate::i18n::tr;
use crate::state::Snapshot;
use crate::trf;
use crate::ui::{self, Page, C};

struct People {
    column: gtk::Box,
}

pub fn new(_c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, _header, column) = ui::page(&tr("People"), None);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    column.append(&body);
    ("people", view.upcast(), Rc::new(People { column: body }))
}

fn role_group(
    c: &C,
    s: &Snapshot,
    role: &str,
    title: &str,
    what: &str,
    names: &[String],
) -> adw::PreferencesGroup {
    // one login screen account: changed, not added to; and nobody removes themselves as admin
    let single = role == "greeter";
    let g = adw::PreferencesGroup::builder()
        .title(title)
        .description(what)
        .build();
    for n in names {
        let r = adw::ActionRow::builder()
            .title(if *n == s.me {
                trf!("{n} (you)", n = n)
            } else {
                n.clone()
            })
            .build();
        r.add_prefix(&gtk::Image::from_icon_name("avatar-default-symbolic"));
        if s.admin && !single && !(role == "admin" && *n == s.me) {
            let b = ui::icon_button("list-remove-symbolic", &trf!("Remove {n}", n = n));
            let (c2, role, n2) = (c.clone(), role.to_string(), n.clone());
            b.connect_clicked(move |_| {
                c2.act(
                    Op::PolicyEdit {
                        add: false,
                        role: role.clone(),
                        name: n2.clone(),
                    },
                    trf!("{n2} removed", n2 = n2),
                );
            });
            r.add_suffix(&b);
        }
        g.add(&r);
    }
    if names.is_empty() {
        g.add(&adw::ActionRow::builder().title(tr("Nobody")).build());
    }
    if s.admin {
        let e = adw::EntryRow::builder()
            .title(match (single, names.is_empty()) {
                (true, true) => tr("Its user name"),
                (true, false) => tr("Use another account"),
                _ => tr("Add someone by their user name"),
            })
            .show_apply_button(true)
            .build();
        let (c2, role) = (c.clone(), role.to_string());
        e.connect_apply(move |e| {
            let name = e.text().trim().to_string();
            if name.is_empty() {
                return;
            }
            e.set_text("");
            c2.act(
                Op::PolicyEdit {
                    add: true,
                    role: role.clone(),
                    name: name.clone(),
                },
                trf!("{name} added", name = name),
            );
        });
        g.add(&e);
    }
    g
}

impl Page for People {
    fn render(&self, c: &C, s: &Snapshot) {
        ui::empty_box(&self.column);
        if !s.reached {
            return;
        }
        self.column.append(&role_group(
            c,
            s,
            "admin",
            &tr("Admins"),
            &tr("Make and change seats, and lend them their screens"),
            &s.policy.admins,
        ));
        self.column.append(&role_group(
            c,
            s,
            "user",
            &tr("Seat users"),
            &tr("May sit at a seat, with their own desktop"),
            &s.policy.users,
        ));
        let greeter: Vec<String> = s.policy.greeter.iter().cloned().collect();
        self.column.append(&role_group(
            c,
            s,
            "greeter",
            &tr("Login screen account"),
            &tr("Runs the login screens, and owns nothing else"),
            &greeter,
        ));
        let g = adw::PreferencesGroup::builder()
            .title(tr("Seat users can’t"))
            .build();
        for t in [
            tr("Suspend, restart or turn off the computer"),
            tr("Take a device or a screen"),
            tr("See the drives and sound of other seats"),
        ] {
            g.add(&adw::ActionRow::builder().title(t).build());
        }
        self.column.append(&g);
    }
}
