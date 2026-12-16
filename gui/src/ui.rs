//! What every page shares: the snapshot, asking the service, toasts and dialogs, and small widgets.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};
use hyprseatd::api::{self, Op, Response};

use crate::client;
use crate::i18n::tr;
use crate::state::{self, Snapshot};
use crate::trf;

pub trait Page {
    fn render(&self, c: &C, s: &Snapshot);
}

/// Called after each render, with what was rendered.
pub type After = Box<dyn Fn(&Snapshot)>;

pub struct Ctx {
    pub window: adw::ApplicationWindow,
    pub toasts: adw::ToastOverlay,
    pub snap: RefCell<Rc<Snapshot>>,
    pub pages: RefCell<Vec<Rc<dyn Page>>>,
    /// Called after each render (the sidebar's counts).
    pub after: RefCell<Option<After>>,
    loading: Cell<bool>,
    again: Cell<bool>,
}

pub type C = Rc<Ctx>;

impl Ctx {
    pub fn new(window: adw::ApplicationWindow, toasts: adw::ToastOverlay) -> C {
        Rc::new(Ctx {
            window,
            toasts,
            snap: RefCell::new(Rc::new(Snapshot::default())),
            pages: RefCell::new(Vec::new()),
            after: RefCell::new(None),
            loading: Cell::new(false),
            again: Cell::new(false),
        })
    }

    pub fn snapshot(&self) -> Rc<Snapshot> {
        self.snap.borrow().clone()
    }

    /// Asks for everything again, and shows it (one load at a time; changes meanwhile load again).
    pub fn refresh(self: &Rc<Self>) {
        if self.loading.replace(true) {
            self.again.set(true);
            return;
        }
        let c = self.clone();
        glib::spawn_future_local(async move {
            let s = gio::spawn_blocking(state::load).await.unwrap_or_default();
            *c.snap.borrow_mut() = Rc::new(s);
            c.render();
            c.loading.set(false);
            if c.again.replace(false) {
                c.refresh();
            }
        });
    }

    pub fn render(self: &Rc<Self>) {
        let s = self.snapshot();
        let pages: Vec<_> = self.pages.borrow().clone();
        for p in pages {
            p.render(self, &s);
        }
        if let Some(f) = self.after.borrow().as_ref() {
            f(&s);
        }
    }

    pub fn toast(&self, text: &str) {
        let t = adw::Toast::new(text);
        t.set_timeout(4);
        self.toasts.add_toast(t);
    }

    /// Does `op`; then `done` with the answer, or the service's reason in a toast. Refreshes after.
    pub fn run(self: &Rc<Self>, op: Op, done: impl FnOnce(&C, Response) + 'static) {
        let c = self.clone();
        glib::spawn_future_local(async move {
            match client::ask(op).await {
                Ok(r) => done(&c, r),
                Err(e) => c.toast(&sentence(&e)),
            }
            c.refresh();
        });
    }

    /// Does `op`, and says `ok` when it is done.
    pub fn act(self: &Rc<Self>, op: Op, ok: impl Into<String>) {
        let ok = ok.into();
        self.run(op, move |c, _| c.toast(&ok));
    }

    /// Asks before something that cannot be taken back: `yes` is the action's own word.
    pub fn confirm(
        self: &Rc<Self>,
        heading: &str,
        body: &str,
        yes: &str,
        destructive: bool,
        then: impl FnOnce(&C) + 'static,
    ) {
        let d = adw::AlertDialog::new(Some(heading), Some(body));
        d.add_response("cancel", &tr("Cancel"));
        d.add_response("yes", yes);
        d.set_response_appearance(
            "yes",
            if destructive {
                adw::ResponseAppearance::Destructive
            } else {
                adw::ResponseAppearance::Suggested
            },
        );
        d.set_default_response(Some(if destructive { "cancel" } else { "yes" }));
        d.set_close_response("cancel");
        let c = self.clone();
        let then = RefCell::new(Some(then));
        d.connect_response(None, move |_, r| {
            if r == "yes" {
                if let Some(f) = then.take() {
                    f(&c);
                }
            }
        });
        d.present(Some(&self.window));
    }
}

/// This program, by its path (`argv[0]` if it was replaced meanwhile, as by an update).
fn this_program() -> std::path::PathBuf {
    std::env::current_exe()
        .ok()
        .filter(|p| p.exists())
        .or_else(|| std::env::args_os().next().map(Into::into))
        .unwrap_or_else(|| "hyprseat-app".into())
}

/// Opens the app (`args`: where), on its own: it stays when whatever opened it goes.
pub fn open_app(args: &[&str]) {
    let mut c = std::process::Command::new(this_program());
    c.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    match c.spawn() {
        Ok(mut child) => {
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        Err(e) => eprintln!("hyprseat-app: {e}"),
    }
}

/// This program again, in place of this one (`args`: how): the language changed.
pub fn restart_program(args: &[&str]) {
    use std::os::unix::process::CommandExt;
    let e = std::process::Command::new(this_program()).args(args).exec();
    eprintln!("hyprseat-app: starting again: {e}");
}

/// Applies the settings' size and colours to the app's windows, now and from now on.
pub fn apply_look(s: &crate::settings::Settings) {
    thread_local! {
        // the system's text resolution: the sizes are of it
        static BASE: std::cell::Cell<i32> = const { std::cell::Cell::new(0) };
    }
    if let Some(g) = gtk::Settings::default() {
        let base = BASE.with(|b| {
            if b.get() <= 0 {
                let d = g.gtk_xft_dpi();
                b.set(if d > 0 { d } else { 96 * 1024 });
            }
            b.get()
        });
        g.set_gtk_xft_dpi(base * s.size as i32 / 100);
    }
    // what the text does not size: icons, check marks, switches
    thread_local! {
        static SIZES: gtk::CssProvider = {
            let p = gtk::CssProvider::new();
            if let Some(d) = gtk::gdk::Display::default() {
                gtk::style_context_add_provider_for_display(
                    &d,
                    &p,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
                );
            }
            p
        };
    }
    let px = |n: u32| n * s.size / 100;
    let css = if s.size == 100 {
        String::new()
    } else {
        format!(
            "window, popover, .normal-icons {{ -gtk-icon-size: {}px; }}
             .large-icons {{ -gtk-icon-size: {}px; }}
             check, radio {{ min-width: {c}px; min-height: {c}px; -gtk-icon-size: {c}px; }}
             switch {{ border-radius: {}px; }}
             switch > slider {{ min-width: {s}px; min-height: {s}px; }}",
            px(16),
            px(32),
            px(14),
            c = px(14),
            s = px(20),
        )
    };
    SIZES.with(|p| p.load_from_string(&css));
    adw::StyleManager::default().set_color_scheme(match s.style.as_str() {
        "light" => adw::ColorScheme::ForceLight,
        "dark" => adw::ColorScheme::ForceDark,
        _ => adw::ColorScheme::Default,
    });
}

/// The service's reasons, in the user's language; they start lower case: shown as a sentence.
pub fn sentence(s: &str) -> String {
    let s = crate::i18n::service(s);
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().chain(c).collect(),
        None => String::new(),
    }
}

/// The colour of a seat's number: the same seat, the same colour, on every screen of the app.
pub fn hue(n: usize) -> &'static str {
    const HUES: [&str; 8] = [
        "blue", "orange", "green", "pink", "purple", "teal", "red", "yellow",
    ];
    HUES[(n.max(1) - 1) % HUES.len()]
}

/// A seat's number in its colour.
pub fn chip(n: usize) -> gtk::Label {
    let l = gtk::Label::new(Some(&n.to_string()));
    l.add_css_class("chip");
    l.add_css_class(hue(n));
    l.set_valign(gtk::Align::Center);
    l
}

/// A list in a boxed card, the way libadwaita lists things.
pub fn boxed_list() -> gtk::ListBox {
    let l = gtk::ListBox::new();
    l.set_selection_mode(gtk::SelectionMode::None);
    l.add_css_class("boxed-list");
    l
}

/// Removes every child of a box.
pub fn empty_box(b: &gtk::Box) {
    while let Some(child) = b.first_child() {
        b.remove(&child);
    }
}

/// A page: a header bar over a scrolled, width-limited column. Returns the column.
pub fn page(title: &str, subtitle: Option<&str>) -> (adw::ToolbarView, adw::HeaderBar, gtk::Box) {
    let view = adw::ToolbarView::new();
    let header = adw::HeaderBar::new();
    let t = adw::WindowTitle::new(title, subtitle.unwrap_or(""));
    header.set_title_widget(Some(&t));
    view.add_top_bar(&header);
    let column = gtk::Box::new(gtk::Orientation::Vertical, 24);
    column.set_margin_top(18);
    column.set_margin_bottom(24);
    column.set_margin_start(12);
    column.set_margin_end(12);
    let clamp = adw::Clamp::builder()
        .maximum_size(1100)
        .tightening_threshold(600)
        .child(&column)
        .build();
    let scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&clamp)
        .build();
    view.set_content(Some(&scroll));
    (view, header, column)
}

/// A section: a heading, an optional line under it, and what follows.
pub fn section(title: &str, note: Option<&str>) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let head = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let h = gtk::Label::new(Some(title));
    h.add_css_class("heading");
    h.set_xalign(0.0);
    head.append(&h);
    if let Some(n) = note {
        let l = gtk::Label::new(Some(n));
        l.add_css_class("dim-label");
        l.add_css_class("caption");
        l.set_xalign(0.0);
        l.set_valign(gtk::Align::Baseline);
        head.append(&l);
    }
    b.append(&head);
    b
}

/// A grey line for when a list has nothing in it.
pub fn placeholder(text: &str) -> gtk::Label {
    let l = gtk::Label::new(Some(text));
    l.add_css_class("dim-label");
    l.set_margin_top(12);
    l.set_margin_bottom(12);
    l.set_wrap(true);
    l
}

/// A flat button with an icon and a tooltip.
pub fn icon_button(icon: &str, tip: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icon);
    b.set_tooltip_text(Some(tip));
    b.update_property(&[gtk::accessible::Property::Label(tip)]);
    b.add_css_class("flat");
    b.set_valign(gtk::Align::Center);
    b
}

pub fn text_button(label: &str) -> gtk::Button {
    let b = gtk::Button::with_label(label);
    b.set_valign(gtk::Align::Center);
    b
}

/// Takes `outputs` off the caller's desktop for the seats (`lend`) or puts them back where they
/// were, through their compositor and off the main thread; then `done`, or the reason in a toast.
pub fn desktop(c: &C, outputs: Vec<String>, lend: bool, done: impl FnOnce(&C) + 'static) {
    let c = c.clone();
    glib::spawn_future_local(async move {
        let r = gio::spawn_blocking(move || {
            for o in &outputs {
                if lend {
                    hyprseatd::desktop::lend(o)?;
                } else {
                    hyprseatd::desktop::reclaim(o)?;
                }
            }
            Ok::<(), String>(())
        })
        .await
        .unwrap_or_else(|_| Err(tr("it stopped half way")));
        match r {
            Ok(()) => done(&c),
            Err(e) => c.toast(&sentence(&e)),
        }
        c.refresh();
    });
}

/// Starts `st` again as it was (its screens, devices and person); the screens of the caller's
/// desktop among them are lent first.
pub fn start_again(c: &C, st: &api::SeatStatus) {
    let s = c.snapshot();
    let lend: Vec<String> = st
        .outputs
        .iter()
        .filter(|o| s.output(o).is_some_and(|x| s.mine(x)))
        .cloned()
        .collect();
    let op = Op::Start {
        seat: st.seat.clone(),
        user: person(&st.user).map(String::from),
        outputs: st.outputs.clone(),
        devices: st.devices.clone(),
    };
    let seat = st.seat.clone();
    let go = move |c: &C| {
        let seat2 = seat.clone();
        c.run(op, move |c, _| {
            crate::recent::forget(&seat2);
            c.toast(&trf!("{seat2} started", seat2 = seat2));
        });
    };
    if lend.is_empty() {
        go(c);
    } else {
        desktop(c, lend, true, go);
    }
}

/// A seat stopped: its screens stay free for the next one, and the toast offers them back to the
/// desktop.
pub fn stopped(c: &C, seat: &str, outputs: Vec<String>) {
    let t = adw::Toast::new(&trf!("{seat} stopped", seat = seat));
    t.set_timeout(8);
    if !outputs.is_empty() {
        t.set_button_label(Some(&tr("Use on my desktop")));
        let c2 = c.clone();
        t.connect_button_clicked(move |_| {
            desktop(&c2, outputs.clone(), false, |c| {
                c.toast(&tr("Back on your desktop"))
            })
        });
    }
    c.toasts.add_toast(t);
}

/// Puts the name of the seat that has `output` on it for a few seconds: through the service for a
/// seat's screen, by ourselves (`hyprseat-overlay`) for one of the caller's own.
pub fn show_on(c: &C, output: &str) {
    let s = c.snapshot();
    let Some(o) = s.output(output) else { return };
    if o.seat.is_some() {
        c.run(
            Op::Show {
                output: output.into(),
                seconds: None,
            },
            |_, _| {},
        );
        return;
    }
    let overlay = std::env::var_os("HYPRSEAT_OVERLAY")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .and_then(|p| Some(p.parent()?.join("hyprseat-overlay")))
        });
    let spawned = overlay.map(|o| {
        std::process::Command::new(o)
            .args(["--title", &tr("Your desktop"), "--output", output])
            .stdin(std::process::Stdio::null())
            .spawn()
    });
    match spawned {
        Some(Ok(mut child)) => {
            // reaped when it is done
            std::thread::spawn(move || child.wait());
        }
        _ => c.toast(&tr("Hyprseat's overlay is not installed")),
    }
}

/// What a seat is doing, in words, and its dot's class.
pub fn state_words(state: &str, user: &str) -> (String, &'static str) {
    match state {
        "starting" => (tr("Starting"), "start"),
        "waiting" => (tr("Screen off"), "wait"),
        "greeter" => (tr("Login screen"), "login"),
        _ if person(user).is_none() => (tr("Login screen"), "login"),
        _ => (tr("In use"), "use"),
    }
}

/// The person on a seat, if anyone (the service says `-` for nobody).
pub fn person(user: &str) -> Option<&str> {
    (!user.is_empty() && user != "-").then_some(user)
}

pub fn state_badge(state: &str, user: &str) -> gtk::Box {
    let (words, class) = state_words(state, user);
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    b.set_valign(gtk::Align::Center);
    let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    dot.add_css_class("state-dot");
    dot.add_css_class(class);
    dot.set_valign(gtk::Align::Center);
    b.append(&dot);
    let l = gtk::Label::new(Some(&words));
    l.add_css_class("dim-label");
    b.append(&l);
    b
}
