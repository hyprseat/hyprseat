//! Setups: the menu in the Seats header (switch with one click), and saving what runs now.

use std::rc::Rc;

use adw::prelude::*;
use hyprseatd::api::{self, Op};

use crate::i18n::tr;
use crate::state::{self, Snapshot};
use crate::trf;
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
        let save = gtk::Button::with_label(&tr("Save what runs now…"));
        save.add_css_class("flat");
        if let Some(l) = save.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        col.append(&save);
        popover.set_child(Some(&col));
        let button = gtk::MenuButton::builder()
            .popover(&popover)
            .tooltip_text(tr("Setups: what runs, saved to come back to"))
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
        // the name alone keeps the header short; the tooltip says what it is
        self.button.set_label(&match &s.current {
            Some(n) => n.clone(),
            None => tr("Setup"),
        });
        self.button.set_tooltip_text(Some(&match &s.current {
            Some(n) => trf!("Setup · {n}", n = n),
            None => tr("Setups: what runs, saved to come back to"),
        }));
        ui::empty_box(&self.list);
        if s.setups.is_empty() {
            let l = ui::placeholder(&tr("Nothing saved yet."));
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
            let del = ui::icon_button("user-trash-symbolic", &trf!("Delete {name}", name = u.name));
            {
                let (c, name, pop) = (c.clone(), u.name.clone(), self.popover.clone());
                del.connect_clicked(move |_| {
                    pop.popdown();
                    let n = name.clone();
                    c.confirm(
                        &trf!("Delete {name}?", name = name),
                        &tr("What runs now does not change."),
                        &tr("Delete"),
                        true,
                        move |c| {
                            c.act(
                                Op::SetupDelete { name: n.clone() },
                                trf!("{n} deleted", n = n),
                            )
                        },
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
        "login" => tr("when I log in"),
        "outputs" => {
            let outs: Vec<&String> = u.seats.iter().flat_map(|x| &x.outputs).collect();
            match outs.as_slice() {
                [one] => trf!(
                    "when the {screen} turns on",
                    screen = s
                        .output(one)
                        .map(state::screen_name)
                        .unwrap_or_else(|| (*one).clone())
                ),
                _ => tr("when its screens turn on"),
            }
        }
        _ => String::new(),
    }
}

/// "tv and guest · when the TV turns on".
fn describe(s: &Snapshot, u: &api::Setup) -> String {
    let names: Vec<&str> = u.seats.iter().map(|x| x.seat.as_str()).collect();
    let seats = match names.as_slice() {
        [] => tr("No seat"),
        [one] => (*one).to_string(),
        [rest @ .., last] => trf!("{list} and {last}", list = rest.join(", "), last = last),
    };
    match starts_words(s, u) {
        w if w.is_empty() => seats,
        w => trf!("{seats} · {w}", seats = seats, w = w),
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
        [rest @ .., last] => trf!("{list} and {last}", list = rest.join(", "), last = last),
    }
}

fn switch(c: &C, u: &api::Setup) {
    let s = c.snapshot();
    let (stop, again, start) = plan(&s, u);
    let mut lines = Vec::new();
    if !stop.is_empty() {
        lines.push(trf!(
            "Stops {seats}: what is not saved there is lost.",
            seats = and_list(&stop)
        ));
    }
    if !again.is_empty() {
        lines.push(trf!(
            "Starts {seats} again, as saved.",
            seats = and_list(&again)
        ));
    }
    if !start.is_empty() {
        lines.push(trf!("Starts {seats}.", seats = and_list(&start)));
    }
    if lines.is_empty() {
        lines.push(tr(
            "The seats are already as saved; shares and sound follow it.",
        ));
    }
    let name = u.name.clone();
    c.confirm(
        &trf!("Switch to {name}?", name = name),
        &lines.join("\n"),
        &tr("Switch"),
        !stop.is_empty() || !again.is_empty(),
        move |c| {
            let n = name.clone();
            c.run(Op::SetupApply { name: n.clone() }, move |c, r| {
                match r.problems.unwrap_or_default().as_slice() {
                    [] => c.toast(&trf!("Switched to {n}", n = n)),
                    p => c.toast(&trf!(
                        "Switched to {n}, except: {problems}",
                        n = n,
                        problems = p.join("; ")
                    )),
                }
            });
        },
    );
}

/// "Save what runs now": everything that runs, ticked; untick what does not belong.
pub fn save_dialog(c: &C) {
    let s = c.snapshot();
    let dialog = adw::Dialog::builder()
        .title(tr("Save what runs now"))
        .content_width(480)
        .build();
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    header.set_show_end_title_buttons(false);
    header.set_show_start_title_buttons(false);
    let cancel = gtk::Button::with_label(&tr("Cancel"));
    let save = gtk::Button::with_label(&tr("Save"));
    save.add_css_class("suggested-action");
    header.pack_start(&cancel);
    header.pack_end(&save);
    view.add_top_bar(&header);
    let page = adw::PreferencesPage::new();

    let g = adw::PreferencesGroup::new();
    let name = adw::EntryRow::builder().title(tr("Name")).build();
    if let Some(cur) = &s.current {
        name.set_text(cur);
    }
    g.add(&name);
    page.add(&g);

    let seats = adw::PreferencesGroup::builder().title(tr("Seats")).build();
    let mut seat_checks = Vec::new();
    for st in s.numbered() {
        let r = adw::SwitchRow::builder()
            .title(&st.seat)
            .subtitle(
                ui::person(&st.user)
                    .map(String::from)
                    .unwrap_or_else(|| tr("Login screen")),
            )
            .active(true)
            .build();
        r.add_prefix(&ui::chip(s.number(&st.seat).unwrap_or(0)));
        seats.add(&r);
        seat_checks.push((st.seat.clone(), r));
    }
    if s.seats.is_empty() {
        seats.add(
            &adw::ActionRow::builder()
                .title(tr("No seat runs now"))
                .build(),
        );
    }
    page.add(&seats);

    let also = adw::PreferencesGroup::builder().title(tr("Also")).build();
    let mut share_checks = Vec::new();
    for d in s.devices.iter().filter(|d| !d.shared.is_empty()) {
        let r = adw::SwitchRow::builder()
            .title(trf!("{name} shared", name = d.name))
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
            tr("your desktop")
        } else {
            a.to.clone()
        };
        let r = adw::SwitchRow::builder()
            .title(trf!("Sound of the {screen}", screen = screen))
            .subtitle(trf!("plays on {to}", to = to))
            .active(true)
            .build();
        also.add(&r);
        audio_checks.push((a.output.clone(), r));
    }
    if !share_checks.is_empty() || !audio_checks.is_empty() {
        page.add(&also);
    }

    let when = adw::PreferencesGroup::new();
    let starts = adw::ComboRow::builder().title(tr("Starts")).build();
    let outs: Vec<String> = s.seats.iter().flat_map(|x| x.outputs.clone()).collect();
    let by_outputs = match outs.as_slice() {
        [one] => trf!(
            "When the {screen} turns on",
            screen = s
                .output(one)
                .map(state::screen_name)
                .unwrap_or_else(|| one.clone())
        ),
        _ => tr("When its screens turn on"),
    };
    let model = gtk::StringList::new(&[&tr("When I pick it"), &tr("When I log in"), &by_outputs]);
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
            c.act(op, trf!("Saved as {n}", n = n));
        });
    }
    dialog.present(Some(&c.window));
}
