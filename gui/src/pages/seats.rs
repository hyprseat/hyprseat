//! Seats: the screens, and every seat with who sits there, its screens, its devices and its state.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use hyprseatd::api;

use crate::i18n::tr;
use crate::pages::{newseat, seat, setups};
use crate::state::{self, Snapshot};
use crate::trf;
use crate::ui::{self, Page, C};

#[derive(Clone, Copy, PartialEq)]
enum Filter {
    All,
    Use,
    Login,
    Off,
}

struct Seats {
    stack: gtk::Stack,
    down: adw::StatusPage,
    screens: gtk::Box,
    tabs: Vec<(Filter, gtk::ToggleButton)>,
    list: gtk::Box,
    query: RefCell<String>,
    filter: Cell<Filter>,
    setup: setups::Menu,
    new_seat: gtk::Button,
    title: adw::WindowTitle,
}

pub fn new(c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, header, column) = ui::page(&tr("Seats"), None);
    let title = header
        .title_widget()
        .and_downcast::<adw::WindowTitle>()
        .expect("a window title");

    let new_seat = gtk::Button::with_label(&tr("New seat"));
    new_seat.add_css_class("suggested-action");
    header.pack_end(&new_seat);
    let setup = setups::Menu::new(c);
    header.pack_end(&setup.button);

    let screens = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&screens);

    // the filters stay while the list under them is rebuilt; the search goes under them in a
    // narrow window
    let bar = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .max_children_per_line(2)
        .column_spacing(12)
        .row_spacing(12)
        .build();
    let tabs_box = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    tabs_box.add_css_class("linked");
    let mut tabs = Vec::new();
    let mut first: Option<gtk::ToggleButton> = None;
    for f in [Filter::All, Filter::Use, Filter::Login, Filter::Off] {
        let b = gtk::ToggleButton::new();
        if let Some(g) = &first {
            b.set_group(Some(g));
        } else {
            b.set_active(true);
            first = Some(b.clone());
        }
        tabs_box.append(&b);
        tabs.push((f, b));
    }
    tabs_box.set_halign(gtk::Align::Start);
    bar.append(&tabs_box);
    let search = gtk::SearchEntry::new();
    search.set_placeholder_text(Some(&tr("Find a seat or person")));
    search.set_hexpand(true);
    search.set_halign(gtk::Align::Fill);
    search.set_width_chars(16);
    bar.append(&search);
    // the children are not buttons of the flow box: nothing to focus or activate there
    let mut child = bar.first_child();
    while let Some(c) = child {
        c.set_focusable(false);
        child = c.next_sibling();
    }
    let all = gtk::Box::new(gtk::Orientation::Vertical, 12);
    all.append(&bar);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    all.append(&list);
    column.append(&all);

    let down = adw::StatusPage::builder()
        .icon_name("network-offline-symbolic")
        .title(tr("Hyprseat's service is not running"))
        .build();
    let stack = gtk::Stack::new();
    stack.add_named(&view, Some("up"));
    stack.add_named(&down, Some("down"));

    let p = Rc::new(Seats {
        stack: stack.clone(),
        down,
        screens,
        tabs,
        list,
        query: RefCell::new(String::new()),
        filter: Cell::new(Filter::All),
        setup,
        new_seat: new_seat.clone(),
        title,
    });
    {
        let c = c.clone();
        new_seat.connect_clicked(move |_| newseat::open(&c, None));
    }
    for (f, b) in &p.tabs {
        let (p2, c2, f) = (Rc::downgrade(&p), c.clone(), *f);
        b.connect_toggled(move |b| {
            if let (true, Some(p)) = (b.is_active(), p2.upgrade()) {
                p.filter.set(f);
                p.render(&c2, &c2.snapshot());
            }
        });
    }
    {
        let (p2, c2) = (Rc::downgrade(&p), c.clone());
        search.connect_search_changed(move |e| {
            if let Some(p) = p2.upgrade() {
                *p.query.borrow_mut() = e.text().to_lowercase();
                p.render(&c2, &c2.snapshot());
            }
        });
    }
    ("seats", stack.upcast(), p)
}

/// The words for a seat's screens: their names, and which are off.
fn screens_words(s: &Snapshot, outputs: &[String]) -> String {
    let names: Vec<String> = outputs
        .iter()
        .map(|o| match s.output(o) {
            Some(out) if out.connected => state::screen_name(out),
            Some(out) => trf!("{screen} (off)", screen = state::screen_name(out)),
            None => o.clone(),
        })
        .collect();
    names.join(" + ")
}

fn matches(f: Filter, st: &api::SeatStatus) -> bool {
    let (_, class) = ui::state_words(&st.state, &st.user);
    match f {
        Filter::All => true,
        Filter::Use => class == "use",
        Filter::Login => class == "login",
        Filter::Off => class == "wait",
    }
}

impl Page for Seats {
    fn render(&self, c: &C, s: &Snapshot) {
        if !s.reached {
            self.down.set_description(Some(&trf!(
                "The app shows and changes seats through hyprseatd. Once it runs, this fills in.\n\n{error}",
                error = ui::sentence(s.error.as_deref().unwrap_or(""))
            )));
            self.stack.set_visible_child_name("down");
            return;
        }
        self.stack.set_visible_child_name("up");
        self.new_seat.set_visible(s.admin);
        self.setup.render(c, s);
        let free = s.outputs.iter().filter(|o| s.free(o)).count();
        let shown = s.outputs.iter().filter(|o| o.connected).count();
        self.title.set_subtitle(&match (shown, free) {
            (1, _) => tr("1 screen"),
            (n, 0) => trf!("{n} screens", n = n),
            (n, f) => trf!("{n} screens · {f} free", n = n, f = f),
        });

        self.render_screens(c, s);

        for (f, b) in &self.tabs {
            let n = s.seats.iter().filter(|st| matches(*f, st)).count()
                + usize::from(matches!(f, Filter::All | Filter::Use));
            let label = match f {
                Filter::All => tr("All"),
                Filter::Use => tr("In use"),
                Filter::Login => tr("Login screen"),
                Filter::Off => tr("Screen off"),
            };
            b.set_label(&trf!("{label}  {n}", label = label, n = n));
        }

        ui::empty_box(&self.list);
        let q = self.query.borrow().clone();
        let f = self.filter.get();
        let list = ui::boxed_list();
        let mut any = false;
        let mine: Vec<String> = s
            .outputs
            .iter()
            .filter(|o| s.mine(o))
            .map(|o| o.name.clone())
            .collect();
        if matches!(f, Filter::All | Filter::Use)
            && (q.is_empty() || tr("your desktop").to_lowercase().contains(&q) || s.me.contains(&q))
        {
            let r = adw::ActionRow::builder()
                .title(tr("Your desktop"))
                .subtitle(format!(
                    "{} · {}",
                    s.me,
                    if mine.is_empty() {
                        tr("No screen")
                    } else {
                        screens_words(s, &mine)
                    }
                ))
                .build();
            r.add_prefix(&ui::chip(1));
            r.add_suffix(&ui::state_badge("running", &s.me));
            list.append(&r);
            any = true;
        }
        for st in s.numbered() {
            if !matches(f, st) {
                continue;
            }
            let who = ui::person(&st.user)
                .map(String::from)
                .unwrap_or_else(|| tr("Nobody signed in"));
            if !q.is_empty()
                && !st.seat.to_lowercase().contains(&q)
                && !who.to_lowercase().contains(&q)
                && !screens_words(s, &st.outputs).to_lowercase().contains(&q)
            {
                continue;
            }
            let n = s.number(&st.seat).unwrap_or(0);
            let r = adw::ActionRow::builder()
                .title(&st.seat)
                .subtitle(format!(
                    "{who} · {} · {}",
                    screens_words(s, &st.outputs),
                    state::devices_in_words(s, &st.devices)
                ))
                .activatable(true)
                .build();
            r.add_prefix(&ui::chip(n));
            r.add_suffix(&ui::state_badge(&st.state, &st.user));
            if s.admin {
                r.add_suffix(&actions(c, st));
            }
            r.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
            let (c2, name) = (c.clone(), st.seat.clone());
            r.connect_activated(move |_| seat::open(&c2, &name));
            list.append(&r);
            any = true;
        }
        // the seats stopped lately: started again as they were with one click
        let stopped: Vec<api::SeatStatus> = if s.admin && f == Filter::All {
            crate::recent::all()
                .into_iter()
                .filter(|x| !s.seats.iter().any(|r| r.seat == x.seat))
                .filter(|x| {
                    q.is_empty()
                        || x.seat.to_lowercase().contains(&q)
                        || ui::person(&x.user).is_some_and(|p| p.to_lowercase().contains(&q))
                })
                .collect()
        } else {
            Vec::new()
        };
        if any {
            self.list.append(&list);
        }
        if !stopped.is_empty() {
            let sec = ui::section(&tr("Stopped lately"), None);
            sec.set_margin_top(18);
            let l = ui::boxed_list();
            for st in &stopped {
                let who = ui::person(&st.user)
                    .map(String::from)
                    .unwrap_or_else(|| tr("Login screen"));
                let r = adw::ActionRow::builder()
                    .title(&st.seat)
                    .subtitle(format!(
                        "{who} · {} · {}",
                        screens_words(s, &st.outputs),
                        state::devices_in_words(s, &st.devices)
                    ))
                    .build();
                r.add_prefix(&gtk::Image::from_icon_name("media-playback-stop-symbolic"));
                // its screens must not be another seat's now
                let taken = st
                    .outputs
                    .iter()
                    .find_map(|o| s.output(o).and_then(|x| x.seat.clone()));
                let start = ui::text_button(&tr("Start"));
                match &taken {
                    Some(other) => {
                        start.set_sensitive(false);
                        start.set_tooltip_text(Some(&trf!(
                            "Its screen is {other}’s now",
                            other = other
                        )));
                    }
                    None => start.set_tooltip_text(Some(&tr("Start it again as it was"))),
                }
                {
                    let (c2, st) = (c.clone(), st.clone());
                    start.connect_clicked(move |_| ui::start_again(&c2, &st));
                }
                let forget = ui::icon_button("window-close-symbolic", &tr("Forget it"));
                forget.add_css_class("flat");
                {
                    let (c2, seat) = (c.clone(), st.seat.clone());
                    forget.connect_clicked(move |_| {
                        crate::recent::forget(&seat);
                        c2.render();
                    });
                }
                r.add_suffix(&start);
                r.add_suffix(&forget);
                l.append(&r);
            }
            sec.append(&l);
            self.list.append(&sec);
        }
        if !any && stopped.is_empty() {
            self.list.append(&ui::placeholder(&if q.is_empty() {
                tr("None.")
            } else {
                trf!("No seat matches “{q}”.", q = q)
            }));
        }
    }
}

impl Seats {
    /// The screens, drawn roughly as they are: a tile for each, the number of the seat it shows.
    fn render_screens(&self, c: &C, s: &Snapshot) {
        ui::empty_box(&self.screens);
        let sec = ui::section(&tr("Screens"), None);
        let flow = gtk::FlowBox::new();
        flow.set_selection_mode(gtk::SelectionMode::None);
        flow.set_homogeneous(false);
        flow.set_max_children_per_line(16);
        flow.set_column_spacing(12);
        flow.set_row_spacing(12);
        flow.set_halign(gtk::Align::Start);
        let mut tiles: Vec<(&api::Output, Option<usize>, &str)> = Vec::new();
        for o in &s.outputs {
            if s.mine(o) {
                tiles.push((o, Some(1), "yours"));
            }
        }
        for st in s.numbered() {
            for name in &st.outputs {
                if let Some(o) = s.output(name) {
                    let class = if o.connected { "seat" } else { "off" };
                    tiles.push((o, s.number(&st.seat), class));
                }
            }
        }
        for o in &s.outputs {
            if s.free(o) {
                tiles.push((o, None, "free"));
            }
        }
        if tiles.is_empty() {
            sec.append(&ui::placeholder(&tr("No screen is plugged in.")));
        }
        for (o, n, class) in tiles {
            flow.insert(&tile(c, s, o, n, class), -1);
        }
        sec.append(&flow);
        self.screens.append(&sec);
    }
}

fn tile(c: &C, s: &Snapshot, o: &api::Output, n: Option<usize>, class: &str) -> gtk::Widget {
    let (w, h) = o
        .mode
        .as_deref()
        .and_then(|m| m.split_once('x'))
        .and_then(|(w, h)| Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?)))
        .unwrap_or((1920.0, 1080.0));
    let tw = (w / 24.0).clamp(96.0, 150.0);
    let th = (tw * h / w).clamp(54.0, 110.0);
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let face = gtk::Box::new(gtk::Orientation::Vertical, 0);
    face.add_css_class("screen-tile");
    face.add_css_class(class);
    face.set_size_request(tw as i32, th as i32);
    face.set_halign(gtk::Align::Start);
    if let Some(n) = n {
        let chip = ui::chip(n);
        chip.set_halign(gtk::Align::Start);
        chip.set_valign(gtk::Align::Start);
        face.append(&chip);
    }
    b.append(&face);
    let label = match class {
        "free" => trf!("{name} · free", name = o.name),
        "off" => trf!("{name} · off", name = o.name),
        _ => o.name.clone(),
    };
    let l = gtk::Label::new(Some(&label));
    l.add_css_class("caption");
    l.add_css_class("dim-label");
    l.set_xalign(0.0);
    b.append(&l);
    let owner = match (class, o.seat.as_deref()) {
        ("yours", _) => tr("your desktop"),
        ("free", _) => tr("free"),
        (_, Some(seat)) => trf!("seat {seat}", seat = seat),
        _ => String::new(),
    };
    b.set_tooltip_text(Some(&format!("{} · {owner}", state::screen_name(o))));
    let click = gtk::GestureClick::new();
    let (c2, seat, name, free, admin) = (
        c.clone(),
        o.seat.clone(),
        o.name.clone(),
        class == "free",
        s.admin,
    );
    click.connect_released(move |_, _, _, _| {
        if let Some(seat) = &seat {
            seat::open(&c2, seat);
        } else if free && admin {
            newseat::open(&c2, Some(name.clone()));
        }
    });
    b.add_controller(click);
    b.upcast()
}

/// A seat's own menu: show its name on its screens, stop it.
fn actions(c: &C, st: &api::SeatStatus) -> gtk::MenuButton {
    let pop = gtk::Popover::new();
    let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let show = gtk::Button::with_label(&tr("Show its name on its screens"));
    show.add_css_class("flat");
    let restart = gtk::Button::with_label(&tr("Restart…"));
    restart.add_css_class("flat");
    let stop = gtk::Button::with_label(&tr("Stop…"));
    stop.add_css_class("flat");
    for b in [&show, &restart, &stop] {
        if let Some(l) = b.child().and_downcast::<gtk::Label>() {
            l.set_xalign(0.0);
        }
        col.append(b);
    }
    pop.set_child(Some(&col));
    let m = gtk::MenuButton::builder()
        .icon_name("view-more-symbolic")
        .popover(&pop)
        .valign(gtk::Align::Center)
        .tooltip_text(trf!("More for {seat}", seat = st.seat))
        .build();
    m.add_css_class("flat");
    {
        let (c, outs, pop) = (c.clone(), st.outputs.clone(), pop.clone());
        show.connect_clicked(move |_| {
            pop.popdown();
            for o in &outs {
                ui::show_on(&c, o);
            }
        });
    }
    {
        let (c, st, pop) = (c.clone(), st.clone(), pop.clone());
        restart.connect_clicked(move |_| {
            pop.popdown();
            seat::restart(&c, &st);
        });
    }
    {
        let (c, st, pop) = (c.clone(), st.clone(), pop.clone());
        stop.connect_clicked(move |_| {
            pop.popdown();
            seat::stop(&c, &st);
        });
    }
    m
}
