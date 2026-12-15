//! Setups: the menu in the Seats header (switch with one click), and saving what runs now.

use std::rc::Rc;

use adw::prelude::*;
use hyprseatd::api::{self, Op};

use crate::state::{self, Snapshot};
use crate::ui::{self, C};

pub struct Menu {
    pub button: gtk::MenuButton,
    list: gtk::Box,
    popover: gtk::Popover,
}

impl Menu {
    pub fn new(c: &C) -> Menu {
        let popover = gtk::Popover::new();
        let col = gtk::Box::new(gtk::Orientation::Vertical, 6);
        col.set_margin_top(6);
        col.set_margin_bottom(6);
        col.set_margin_start(6);
        col.set_margin_end(6);
        col.set_width_request(320);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
        col.append(&list);
        col.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
        let save = gtk::Button::with_label("Save what runs now…");
        save.add_css_class("flat");
        if let Some(l) = save.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        col.append(&save);
        popover.set_child(Some(&col));
        let button = gtk::MenuButton::builder()
            .popover(&popover)
            .tooltip_text("Setups: what runs, saved to come back to")
            .build();
        {
            let (c, pop) = (c.clone(), popover.clone());
            save.connect_clicked(move |_| {
                pop.popdown();
                save_dialog(&c);
            });
        }
        Menu {
            button,
            list,
            popover,
        }
    }

    pub fn render(&self, c: &C, s: &Snapshot) {
        self.button.set_visible(s.admin);
        self.button.set_label(&match &s.current {
            Some(n) => format!("Setup · {n}"),
            None => "Setup".into(),
        });
        ui::empty_box(&self.list);
        if s.setups.is_empty() {
            let l = ui::placeholder("Nothing saved yet.");
            self.list.append(&l);
        }
        for u in &s.setups {
            let on = s.current.as_deref() == Some(u.name.as_str());
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let mark = gtk::Image::from_icon_name(if on { "object-select-symbolic" } else { "" });
            mark.set_pixel_size(16);
            mark.set_size_request(16, -1);
            row.append(&mark);
            let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
            let name = gtk::Label::new(Some(&u.name));
            name.set_xalign(0.0);
            let what = gtk::Label::new(Some(&describe(s, u)));
            what.set_xalign(0.0);
            what.add_css_class("caption");
            what.add_css_class("dim-label");
            what.set_wrap(true);
            text.append(&name);
            text.append(&what);
            text.set_hexpand(true);
            row.append(&text);
            let pick = gtk::Button::new();
            pick.set_child(Some(&row));
            pick.add_css_class("flat");
            pick.set_hexpand(true);
            {
                let (c, u, pop) = (c.clone(), u.clone(), self.popover.clone());
                pick.connect_clicked(move |_| {
                    pop.popdown();
                    if !on {
                        switch(&c, &u);
                    }
                });
            }
            let del = ui::icon_button("user-trash-symbolic", &format!("Delete {}", u.name));
            {
                let (c, name, pop) = (c.clone(), u.name.clone(), self.popover.clone());
                del.connect_clicked(move |_| {
                    pop.popdown();
                    let n = name.clone();
                    c.confirm(
                        &format!("Delete {name}?"),
                        "What runs now does not change.",
                        "Delete",
                        true,
                        move |c| c.act(Op::SetupDelete { name: n.clone() }, format!("{n} deleted")),
                    );
                });
            }
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 0);
            line.append(&pick);
            line.append(&del);
            self.list.append(&line);
        }
    }
}

fn starts_words(s: &Snapshot, u: &api::Setup) -> String {
    match u.starts.as_str() {
        "login" => "when I log in".into(),
        "outputs" => {
            let outs: Vec<&String> = u.seats.iter().flat_map(|x| &x.outputs).collect();
            match outs.as_slice() {
                [one] => format!(
                    "when the {} turns on",
                    s.output(one)
                        .map(state::screen_name)
                        .unwrap_or_else(|| (*one).clone())
                ),
                _ => "when its screens turn on".into(),
            }
        }
        _ => String::new(),
    }
}

/// "tv and guest · when the TV turns on".
fn describe(s: &Snapshot, u: &api::Setup) -> String {
    let names: Vec<&str> = u.seats.iter().map(|x| x.seat.as_str()).collect();
    let seats = match names.as_slice() {
        [] => "No seat".to_string(),
        [one] => (*one).to_string(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    };
    match starts_words(s, u) {
        w if w.is_empty() => seats,
        w => format!("{seats} · {w}"),
    }
}

/// What switching to `u` does to what runs: (stops, restarts, starts).
fn plan(s: &Snapshot, u: &api::Setup) -> (Vec<String>, Vec<String>, Vec<String>) {
    let (mut stop, mut again, mut start) = (Vec::new(), Vec::new(), Vec::new());
    for st in &s.seats {
        match u.seats.iter().find(|x| x.seat == st.seat) {
            None => stop.push(st.seat.clone()),
            Some(x) => {
                let mut a = x.outputs.clone();
                let mut b = st.outputs.clone();
                a.sort();
                b.sort();
                let mut da = x.devices.clone();
                let mut db = st.devices.clone();
                da.sort();
                db.sort();
                let same_user = x.user.as_deref() == ui::person(&st.user)
                    || (x.user.is_none() && st.state == "greeter");
                if a != b || da != db || !same_user {
                    again.push(st.seat.clone());
                }
            }
        }
    }
    for x in &u.seats {
        if !s.seats.iter().any(|st| st.seat == x.seat) {
            start.push(x.seat.clone());
        }
    }
    (stop, again, start)
}

fn and_list(v: &[String]) -> String {
    match v {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

fn switch(c: &C, u: &api::Setup) {
    let s = c.snapshot();
    let (stop, again, start) = plan(&s, u);
    let mut lines = Vec::new();
    if !stop.is_empty() {
        lines.push(format!(
            "Stops {}: what is not saved there is lost.",
            and_list(&stop)
        ));
    }
    if !again.is_empty() {
        lines.push(format!("Starts {} again, as saved.", and_list(&again)));
    }
    if !start.is_empty() {
        lines.push(format!("Starts {}.", and_list(&start)));
    }
    if lines.is_empty() {
        lines.push("The seats are already as saved; shares and sound follow it.".into());
    }
    let name = u.name.clone();
    c.confirm(
        &format!("Switch to {name}?"),
        &lines.join("\n"),
        "Switch",
        !stop.is_empty() || !again.is_empty(),
        move |c| {
            let n = name.clone();
            c.run(Op::SetupApply { name: n.clone() }, move |c, r| {
                match r.problems.unwrap_or_default().as_slice() {
                    [] => c.toast(&format!("Switched to {n}")),
                    p => c.toast(&format!("Switched to {n}, except: {}", p.join("; "))),
                }
            });
        },
    );
}

/// "Save what runs now": everything that runs, ticked; untick what does not belong.
pub fn save_dialog(c: &C) {
    let s = c.snapshot();
    let dialog = adw::Dialog::builder()
        .title("Save what runs now")
        .content_width(480)
        .build();
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let cancel = gtk::Button::with_label("Cancel");
    let save = gtk::Button::with_label("Save");
    save.add_css_class("suggested-action");
    header.pack_start(&cancel);
    header.pack_end(&save);
    view.add_top_bar(&header);
    let page = adw::PreferencesPage::new();

    let g = adw::PreferencesGroup::new();
    let name = adw::EntryRow::builder().title("Name").build();
    if let Some(cur) = &s.current {
        name.set_text(cur);
    }
    g.add(&name);
    page.add(&g);

    let seats = adw::PreferencesGroup::builder().title("Seats").build();
    let mut seat_checks = Vec::new();
    for st in s.numbered() {
        let r = adw::SwitchRow::builder()
            .title(&st.seat)
            .subtitle(ui::person(&st.user).unwrap_or("Login screen"))
            .active(true)
            .build();
        r.add_prefix(&ui::chip(s.number(&st.seat).unwrap_or(0)));
        seats.add(&r);
        seat_checks.push((st.seat.clone(), r));
    }
    if s.seats.is_empty() {
        seats.add(&adw::ActionRow::builder().title("No seat runs now").build());
    }
    page.add(&seats);

    let also = adw::PreferencesGroup::builder().title("Also").build();
    let mut share_checks = Vec::new();
    for d in s.devices.iter().filter(|d| !d.shared.is_empty()) {
        let r = adw::SwitchRow::builder()
            .title(format!("{} shared", d.name))
            .subtitle(format!("with {}", d.shared.join(", ")))
            .active(true)
            .build();
        also.add(&r);
        share_checks.push((d.id.clone(), r));
    }
    let mut audio_checks = Vec::new();
    for a in s.audio.iter().filter(|a| a.detached) {
        let screen = s
            .output(&a.output)
            .map(state::screen_name)
            .unwrap_or_else(|| a.output.clone());
        let to = if a.to == "seat0" {
            "your desktop".to_string()
        } else {
            a.to.clone()
        };
        let r = adw::SwitchRow::builder()
            .title(format!("Sound of the {screen}"))
            .subtitle(format!("plays on {to}"))
            .active(true)
            .build();
        also.add(&r);
        audio_checks.push((a.output.clone(), r));
    }
    if !share_checks.is_empty() || !audio_checks.is_empty() {
        page.add(&also);
    }

    let when = adw::PreferencesGroup::new();
    let starts = adw::ComboRow::builder().title("Starts").build();
    let outs: Vec<String> = s.seats.iter().flat_map(|x| x.outputs.clone()).collect();
    let by_outputs = match outs.as_slice() {
        [one] => format!(
            "When the {} turns on",
            s.output(one)
                .map(state::screen_name)
                .unwrap_or_else(|| one.clone())
        ),
        _ => "When its screens turn on".into(),
    };
    let model = gtk::StringList::new(&["When I pick it", "When I log in", &by_outputs]);
    starts.set_model(Some(&model));
    when.add(&starts);
    page.add(&when);

    view.set_content(Some(&page));
    dialog.set_child(Some(&view));
    {
        let d = dialog.clone();
        cancel.connect_clicked(move |_| {
            d.close();
        });
    }
    let check = {
        let (name, save) = (name.clone(), save.clone());
        Rc::new(move || save.set_sensitive(!name.text().trim().is_empty()))
    };
    check();
    {
        let check = check.clone();
        name.connect_changed(move |_| check());
    }
    {
        let (c, d) = (c.clone(), dialog.clone());
        save.connect_clicked(move |_| {
            let n = name.text().trim().to_string();
            let on = |v: &Vec<(String, adw::SwitchRow)>| -> Vec<String> {
                v.iter()
                    .filter(|(_, r)| r.is_active())
                    .map(|(k, _)| k.clone())
                    .collect()
            };
            let op = Op::SetupSave {
                name: n.clone(),
                seats: on(&seat_checks),
                shares: on(&share_checks),
                audio: on(&audio_checks),
                starts: ["manual", "login", "outputs"][starts.selected().min(2) as usize].into(),
            };
            d.close();
            c.act(op, format!("Saved as {n}"));
        });
    }
    dialog.present(Some(&c.window));
}
