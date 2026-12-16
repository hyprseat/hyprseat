//! New seat: its screens, its devices (picked by using them), who sits there, and start.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hyprseatd::api::{self, Op};

use crate::client;
use crate::i18n::tr;
use crate::state::{self, Snapshot};
use crate::trf;
use crate::ui::{self, C};

const STEPS: usize = 4;

struct Wizard {
    c: C,
    snap: Rc<Snapshot>,
    dialog: adw::Dialog,
    stack: gtk::Stack,
    back: gtk::Button,
    next: gtk::Button,
    step: Cell<usize>,
    screens: RefCell<Vec<(String, gtk::CheckButton)>>,
    picked: RefCell<Vec<api::Identified>>,
    picked_rows: gtk::ListBox,
    waiting: adw::ActionRow,
    extra: RefCell<Vec<(String, gtk::CheckButton)>>,
    extra_group: adw::PreferencesGroup,
    /// Bumped to end the identify loop.
    round: Cell<u32>,
    name: adw::EntryRow,
    person: adw::ComboRow,
    people: RefCell<Vec<Option<String>>>,
    review: adw::PreferencesGroup,
    review_rows: RefCell<Vec<gtk::Widget>>,
    add_to: adw::SwitchRow,
}

pub fn open(c: &C, screen: Option<String>) {
    let s = c.snapshot();
    let dialog = adw::Dialog::builder()
        .title(tr("New seat"))
        .content_width(560)
        .content_height(640)
        .build();
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    view.add_top_bar(&header);
    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::SlideLeftRight);
    view.set_content(Some(&stack));
    let bottom = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    bottom.set_margin_top(12);
    bottom.set_margin_bottom(12);
    bottom.set_margin_start(12);
    bottom.set_margin_end(12);
    let back = gtk::Button::with_label(&tr("Back"));
    let next = gtk::Button::with_label(&tr("Next"));
    next.add_css_class("suggested-action");
    let gap = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    gap.set_hexpand(true);
    bottom.append(&back);
    bottom.append(&gap);
    bottom.append(&next);
    view.add_bottom_bar(&bottom);
    dialog.set_child(Some(&view));

    // 1: screens
    let p1 = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::builder()
        .title(tr("Choose its screens"))
        .description(tr("One or more. A screen belongs to one seat at a time."))
        .build();
    let mut screens = Vec::new();
    let free: Vec<&api::Output> = s.outputs.iter().filter(|o| s.free(o)).collect();
    let unplugged: Vec<&api::Output> = s
        .outputs
        .iter()
        .filter(|o| o.seat.is_none() && !o.connected)
        .collect();
    for o in &free {
        let check = gtk::CheckButton::new();
        check.set_active(screen.as_deref() == Some(o.name.as_str()));
        let r = adw::ActionRow::builder()
            .title(state::screen_name(o))
            .subtitle(match &o.mode {
                Some(m) => format!("{} · {m}", o.name),
                None => o.name.clone(),
            })
            .activatable_widget(&check)
            .build();
        r.add_prefix(&check);
        g.add(&r);
        screens.push((o.name.clone(), check));
    }
    if free.is_empty() {
        g.add(
            &adw::ActionRow::builder()
                .title(tr("No screen is free"))
                .subtitle(tr(
                    "Plug one in, stop a seat, or take one of your desktop’s.",
                ))
                .build(),
        );
    }
    p1.add(&g);
    let yours: Vec<&api::Output> = s.outputs.iter().filter(|o| s.mine(o)).collect();
    if yours.len() > 1 {
        let g3 = adw::PreferencesGroup::builder()
            .title(tr("On your desktop"))
            .description(tr(
                "Chosen, it leaves your desktop for this seat. Your desktop keeps one.",
            ))
            .build();
        for o in &yours {
            let check = gtk::CheckButton::new();
            check.set_active(screen.as_deref() == Some(o.name.as_str()));
            let r = adw::ActionRow::builder()
                .title(state::screen_name(o))
                .subtitle(match &o.mode {
                    Some(m) => format!("{} · {m}", o.name),
                    None => o.name.clone(),
                })
                .activatable_widget(&check)
                .build();
            r.add_prefix(&check);
            g3.add(&r);
            screens.push((o.name.clone(), check));
        }
        p1.add(&g3);
    }
    if !unplugged.is_empty() {
        let g2 = adw::PreferencesGroup::builder()
            .title(tr("Not plugged in now"))
            .description(tr("The seat takes it when it is plugged in and on."))
            .build();
        for o in unplugged {
            let check = gtk::CheckButton::new();
            let r = adw::ActionRow::builder()
                .title(&o.name)
                .activatable_widget(&check)
                .build();
            r.add_prefix(&check);
            g2.add(&r);
            screens.push((o.name.clone(), check));
        }
        p1.add(&g2);
    }
    stack.add_named(&p1, Some("1"));

    // 2: devices, by using them
    let p2 = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::builder()
        .title(tr("Press a key on its keyboard, then move its mouse"))
        .description(
            tr("That’s how Hyprseat knows which ones are this seat’s. Devices on other seats are ignored."),
        )
        .build();
    let picked_rows = ui::boxed_list();
    let waiting = adw::ActionRow::builder()
        .title(tr("Waiting for a key or a movement"))
        .build();
    let spinner = adw::Spinner::new();
    waiting.add_prefix(&spinner);
    picked_rows.append(&waiting);
    g.add(&picked_rows);
    p2.add(&g);
    let extra_group = adw::PreferencesGroup::builder()
        .title(tr("Also for this seat"))
        .build();
    p2.add(&extra_group);
    stack.add_named(&p2, Some("2"));

    // 3: who sits there
    let p3 = adw::PreferencesPage::new();
    let g = adw::PreferencesGroup::builder()
        .title(tr("Who sits there"))
        .build();
    let name = adw::EntryRow::builder().title(tr("Name")).build();
    g.add(&name);
    let person = adw::ComboRow::builder().title(tr("Person")).build();
    let mut people = vec![None];
    let mut labels = vec![tr("Login screen")];
    let busy: Vec<&str> = s.seats.iter().filter_map(|x| ui::person(&x.user)).collect();
    for u in &s.policy.users {
        if !busy.contains(&u.as_str()) {
            people.push(Some(u.clone()));
            labels.push(u.clone());
        }
    }
    let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
    person.set_model(Some(&gtk::StringList::new(&refs)));
    g.add(&person);
    p3.add(&g);
    let hint = adw::PreferencesGroup::new();
    hint.set_description(Some(
        &tr("Name: lower-case letters, digits and dashes. With the login screen, whoever sits there signs in with their own password."),
    ));
    p3.add(&hint);
    stack.add_named(&p3, Some("3"));

    // 4: review
    let p4 = adw::PreferencesPage::new();
    let review = adw::PreferencesGroup::new();
    p4.add(&review);
    let add_to = adw::SwitchRow::new();
    if let Some(cur) = &s.current {
        let g = adw::PreferencesGroup::new();
        add_to.set_title(&trf!("Also add it to {cur}", cur = cur));
        add_to.set_active(true);
        g.add(&add_to);
        p4.add(&g);
    }
    stack.add_named(&p4, Some("4"));

    let w = Rc::new(Wizard {
        c: c.clone(),
        snap: s.clone(),
        dialog: dialog.clone(),
        stack,
        back: back.clone(),
        next: next.clone(),
        step: Cell::new(1),
        screens: RefCell::new(screens),
        picked: RefCell::new(Vec::new()),
        picked_rows,
        waiting,
        extra: RefCell::new(Vec::new()),
        extra_group,
        round: Cell::new(0),
        name: name.clone(),
        person,
        people: RefCell::new(people),
        review,
        review_rows: RefCell::new(Vec::new()),
        add_to,
    });
    for (_, check) in w.screens.borrow().iter() {
        let w2 = Rc::downgrade(&w);
        check.connect_toggled(move |_| {
            if let Some(w) = w2.upgrade() {
                w.update();
            }
        });
    }
    {
        let w2 = Rc::downgrade(&w);
        name.connect_changed(move |_| {
            if let Some(w) = w2.upgrade() {
                w.update();
            }
        });
    }
    {
        let w2 = Rc::downgrade(&w);
        back.connect_clicked(move |_| {
            if let Some(w) = w2.upgrade() {
                w.go(w.step.get() - 1);
            }
        });
    }
    {
        let w2 = Rc::downgrade(&w);
        next.connect_clicked(move |_| {
            if let Some(w) = w2.upgrade() {
                if w.step.get() == STEPS {
                    w.start();
                } else {
                    w.go(w.step.get() + 1);
                }
            }
        });
    }
    {
        // closing ends the identify loop
        let w2 = Rc::downgrade(&w);
        dialog.connect_closed(move |_| {
            if let Some(w) = w2.upgrade() {
                w.round.set(w.round.get() + 1);
            }
        });
    }
    w.go(1);
    // the wizard lives as long as its dialog
    let keep = RefCell::new(Some(w));
    dialog.connect_closed(move |_| {
        keep.take();
    });
    dialog.present(Some(&c.window));
}

impl Wizard {
    fn chosen_screens(&self) -> Vec<String> {
        self.screens
            .borrow()
            .iter()
            .filter(|(_, c)| c.is_active())
            .map(|(n, _)| n.clone())
            .collect()
    }

    /// The chosen screens your desktop shows now: lent to the seats before it starts.
    fn desktop_screens(&self) -> Vec<String> {
        self.chosen_screens()
            .into_iter()
            .filter(|n| self.snap.output(n).is_some_and(|o| self.snap.mine(o)))
            .collect()
    }

    fn chosen_devices(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .picked
            .borrow()
            .iter()
            .map(|i| i.device.clone())
            .collect();
        v.extend(
            self.extra
                .borrow()
                .iter()
                .filter(|(_, c)| c.is_active())
                .map(|(d, _)| d.clone()),
        );
        v
    }

    fn name_ok(&self) -> bool {
        let n = self.name.text();
        hyprseatd::seat::seat_id(&n).is_some() && !self.snap.seats.iter().any(|x| x.seat == n)
    }

    fn update(&self) {
        let step = self.step.get();
        self.back.set_visible(step > 1);
        self.next.set_label(&if step == STEPS {
            tr("Start")
        } else {
            tr("Next")
        });
        self.next.set_sensitive(match step {
            // your desktop keeps a screen
            1 => {
                !self.chosen_screens().is_empty()
                    && self.desktop_screens().len()
                        < self
                            .snap
                            .outputs
                            .iter()
                            .filter(|o| self.snap.mine(o))
                            .count()
            }
            2 => !self.chosen_devices().is_empty(),
            3 => self.name_ok(),
            _ => true,
        });
        if step == 3 {
            let n = self.name.text();
            if !n.is_empty() && !self.name_ok() {
                self.name.add_css_class("error");
            } else {
                self.name.remove_css_class("error");
            }
        }
    }

    fn go(self: &Rc<Self>, step: usize) {
        self.step.set(step);
        self.stack.set_visible_child_name(&step.to_string());
        // leaving the devices step ends the loop; coming to it starts one
        self.round.set(self.round.get() + 1);
        match step {
            2 => {
                self.render_extra();
                self.listen();
            }
            3 => {
                self.name.grab_focus();
            }
            4 => self.render_review(),
            _ => {}
        }
        self.update();
    }

    /// Asks the service, again and again while this step shows, for the next device used.
    fn listen(self: &Rc<Self>) {
        let round = self.round.get();
        let w = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            loop {
                let exclude: Vec<String> = match w.upgrade() {
                    Some(w) if w.round.get() == round => {
                        w.picked.borrow().iter().map(|i| i.device.clone()).collect()
                    }
                    _ => return,
                };
                let r = client::ask(Op::Identify {
                    held: false,
                    exclude,
                    seconds: Some(15),
                })
                .await;
                let Some(w) = w.upgrade() else { return };
                if w.round.get() != round {
                    return;
                }
                match r {
                    Ok(r) => {
                        if let Some(i) = r.identified {
                            w.picked.borrow_mut().push(i);
                            w.render_picked();
                            w.render_extra();
                            w.update();
                        }
                    }
                    Err(e) => {
                        w.waiting.set_title(&ui::sentence(&e));
                        return;
                    }
                }
            }
        });
    }

    fn render_picked(self: &Rc<Self>) {
        while let Some(row) = self.picked_rows.row_at_index(0) {
            self.picked_rows.remove(&row);
        }
        for (i, d) in self.picked.borrow().iter().enumerate() {
            let kind = match d.kind.as_str() {
                "keyboard" => tr("Keyboard"),
                "pointer" => tr("Mouse or touchpad"),
                "controller" => tr("Controller"),
                _ => tr("Device"),
            };
            let r = adw::ActionRow::builder()
                .title(&d.name)
                .subtitle(trf!(
                    "{kind} · port {port}",
                    kind = kind,
                    port = d.device.split(':').next().unwrap_or("")
                ))
                .build();
            r.add_prefix(&gtk::Image::from_icon_name(match d.kind.as_str() {
                "keyboard" => "input-keyboard-symbolic",
                "pointer" => "input-mouse-symbolic",
                "controller" => "input-gaming-symbolic",
                _ => "drive-removable-media-symbolic",
            }));
            let b = ui::text_button(&tr("Not this one"));
            b.add_css_class("flat");
            let w = Rc::downgrade(self);
            b.connect_clicked(move |_| {
                if let Some(w) = w.upgrade() {
                    w.picked.borrow_mut().remove(i);
                    w.render_picked();
                    w.render_extra();
                    w.update();
                }
            });
            r.add_suffix(&b);
            self.picked_rows.append(&r);
        }
        let has_keyboard = self.picked.borrow().iter().any(|d| d.kind == "keyboard");
        let has_pointer = self.picked.borrow().iter().any(|d| d.kind == "pointer");
        self.waiting.set_title(&match (has_keyboard, has_pointer) {
            (false, false) => tr("Waiting for a key or a movement"),
            (true, false) => tr("Now move its mouse, or click"),
            (false, true) => tr("Now press a key on its keyboard"),
            (true, true) => tr("Anything else? Use it to add it"),
        });
        self.picked_rows.append(&self.waiting);
    }

    /// The other devices on your desktop the seat could take too (sticks, hubs, controllers).
    fn render_extra(self: &Rc<Self>) {
        let was: Vec<String> = self
            .extra
            .borrow()
            .iter()
            .filter(|(_, c)| c.is_active())
            .map(|(d, _)| d.clone())
            .collect();
        for (_, c) in self.extra.borrow_mut().drain(..) {
            if let Some(row) = c
                .parent()
                .and_then(|p| p.ancestor(adw::ActionRow::static_type()))
            {
                self.extra_group.remove(&row);
            }
        }
        let picked: Vec<String> = self
            .picked
            .borrow()
            .iter()
            .map(|i| i.device.clone())
            .collect();
        let mut extra = Vec::new();
        for d in &self.snap.devices {
            if d.seat.is_some() || !d.shared.is_empty() || !d.selectable || picked.contains(&d.id) {
                continue;
            }
            let check = gtk::CheckButton::new();
            check.set_active(was.contains(&d.id));
            let r = adw::ActionRow::builder()
                .title(&d.name)
                .subtitle(if d.hub {
                    trf!("USB hub, with what is plugged into it · {id}", id = d.id)
                } else {
                    d.id.clone()
                })
                .activatable_widget(&check)
                .build();
            r.add_prefix(&check);
            let w = Rc::downgrade(self);
            check.connect_toggled(move |_| {
                if let Some(w) = w.upgrade() {
                    w.update();
                }
            });
            self.extra_group.add(&r);
            extra.push((d.id.clone(), check));
        }
        self.extra_group.set_visible(!extra.is_empty());
        *self.extra.borrow_mut() = extra;
    }

    fn render_review(&self) {
        for r in self.review_rows.borrow_mut().drain(..) {
            self.review.remove(&r);
        }
        let name = self.name.text().to_string();
        self.review
            .set_title(&trf!("Ready to start {name}", name = name));
        let s = &self.snap;
        let screens: Vec<String> = self
            .chosen_screens()
            .iter()
            .map(|o| {
                s.output(o)
                    .map(state::screen_name)
                    .unwrap_or_else(|| o.clone())
            })
            .collect();
        let devices = self.chosen_devices();
        let mut names: Vec<String> = self
            .picked
            .borrow()
            .iter()
            .map(|i| i.name.clone())
            .collect();
        for d in devices.iter().skip(names.len()) {
            names.push(s.device(d).map(|d| d.name.clone()).unwrap_or(d.clone()));
        }
        let who = self.people.borrow()[self.person.selected() as usize]
            .clone()
            .unwrap_or_else(|| tr("Anyone who signs in"));
        let mut rows = self.review_rows.borrow_mut();
        for (k, v) in [
            (tr("Screens"), screens.join(" + ")),
            (
                tr("Devices"),
                if names.is_empty() {
                    tr("None")
                } else {
                    names.join(", ")
                },
            ),
            (tr("Sound"), tr("With its screen")),
            (tr("Who"), who),
        ] {
            let r = adw::ActionRow::builder()
                .title(k)
                .subtitle(v)
                .css_classes(["property"])
                .build();
            self.review.add(&r);
            rows.push(r.upcast());
        }
    }

    fn start(self: &Rc<Self>) {
        let seat = self.name.text().to_string();
        let user = self.people.borrow()[self.person.selected() as usize].clone();
        let op = Op::Start {
            seat: seat.clone(),
            user,
            outputs: self.chosen_screens(),
            devices: self.chosen_devices(),
        };
        let add_to = (self.add_to.is_active())
            .then(|| self.snap.current.clone())
            .flatten()
            .and_then(|cur| self.snap.setups.iter().find(|u| u.name == cur).cloned());
        self.next.set_sensitive(false);
        self.back.set_sensitive(false);
        self.next.set_label(&tr("Starting…"));
        let w = self.clone();
        let lend = self.desktop_screens();
        glib::spawn_future_local(async move {
            // the screens of your desktop leave it first
            if !lend.is_empty() {
                let r = gio::spawn_blocking(move || {
                    lend.iter().try_for_each(|o| hyprseatd::desktop::lend(o))
                })
                .await
                .unwrap_or_else(|_| Err(tr("it stopped half way")));
                if let Err(e) = r {
                    w.c.toast(&ui::sentence(&e));
                    w.back.set_sensitive(true);
                    w.update();
                    w.c.refresh();
                    return;
                }
            }
            match client::ask(op).await {
                Ok(_) => {
                    if let Some(u) = add_to {
                        let mut seats: Vec<String> =
                            u.seats.iter().map(|x| x.seat.clone()).collect();
                        seats.push(seat.clone());
                        let _ = client::ask(Op::SetupSave {
                            name: u.name.clone(),
                            seats,
                            shares: u.shares.iter().map(|x| x.device.clone()).collect(),
                            audio: u.audio.iter().map(|x| x.output.clone()).collect(),
                            starts: u.starts.clone(),
                        })
                        .await;
                    }
                    w.dialog.close();
                    w.c.toast(&trf!("{seat} started", seat = seat));
                }
                Err(e) => {
                    w.c.toast(&ui::sentence(&e));
                    w.back.set_sensitive(true);
                    w.update();
                }
            }
            w.c.refresh();
        });
    }
}
