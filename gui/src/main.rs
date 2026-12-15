//! hyprseat-app: Hyprseat's app. Seats, screens, devices, drives, sound, people and setups, shown
//! and changed through hyprseatd's API with the rights of whoever runs it (an admin, for most of
//! it). Nothing here is privileged.
//!
//!   hyprseat-app [--page seats|devices|drives|audio|people|system|settings] [--new-seat] [--seat <seat>]
//!   hyprseat-app --panel [--background]
//!
//! `--page` opens that page; `--new-seat` opens the new seat's steps, `--seat` a seat's own.
//! `--panel` is the small panel of whoever sits at a seat: their sticks, what is shared with them.
//! Started with the session as `--panel --background`, it shows itself when a stick of theirs comes
//! in; started again (from the launcher), it shows itself. $HYPRSEAT_SOCKET is the
//! service's socket (/run/hyprseat/api.sock).

mod client;
mod i18n;
mod pages;
mod panel;
mod recent;
mod settings;
mod state;
mod tray;
mod ui;

use std::rc::Rc;

use adw::prelude::*;
use gtk::{gdk, glib};

use crate::i18n::{n_, tr};
use crate::ui::{Ctx, Page};

const APP_ID: &str = "io.github.hyprseat.Hyprseat";

const CSS: &str = "
.chip { min-width: 22px; min-height: 22px; border-radius: 6px; font-weight: 600; font-size: 0.85em; padding: 0 4px; }
.chip.blue   { background: alpha(@blue_3, 0.18);   color: @blue_2; }
.chip.orange { background: alpha(@orange_3, 0.18); color: @orange_2; }
.chip.green  { background: alpha(@green_3, 0.18);  color: @green_2; }
.chip.pink   { background: alpha(#f28fb3, 0.18);   color: #e66c99; }
.chip.purple { background: alpha(@purple_3, 0.18); color: @purple_2; }
.chip.teal   { background: alpha(#2190a4, 0.18);   color: #2aa7bd; }
.chip.red    { background: alpha(@red_3, 0.18);    color: @red_2; }
.chip.yellow { background: alpha(@yellow_5, 0.18); color: @yellow_5; }
.screen-tile { border-radius: 8px; border: 2px solid alpha(currentColor, 0.18); background: alpha(currentColor, 0.04); padding: 6px; }
.screen-tile.free { border-style: dashed; background: none; }
.screen-tile.off { border-style: dashed; opacity: 0.6; }
.screen-tile.yours { border-color: alpha(@accent_bg_color, 0.6); }
.state-dot { min-width: 8px; min-height: 8px; border-radius: 4px; background: alpha(currentColor, 0.4); }
.state-dot.use { background: @green_3; }
.state-dot.wait { background: @yellow_5; }
.state-dot.start { background: @blue_3; }
.sidebar-count { font-size: 0.85em; }
";

/// What to open first, from the command line.
#[derive(Clone, Default)]
struct Start {
    page: Option<String>,
    new_seat: bool,
    seat: Option<String>,
}

fn main() -> glib::ExitCode {
    let mut start = Start::default();
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "--page" => start.page = args.next(),
            "--new-seat" => start.new_seat = true,
            "--seat" => start.seat = args.next(),
            "--panel" => return panel::run(args.next().as_deref() == Some("--background")),
            _ => {
                eprintln!(
                    "usage: hyprseat-app [--page <page>] [--new-seat] [--seat <seat>] | --panel [--background]"
                );
                return glib::ExitCode::FAILURE;
            }
        }
    }
    i18n::choose(settings::Settings::load().language.as_deref());
    let app = adw::Application::builder().application_id(APP_ID).build();
    app.connect_startup(|_| {
        ui::apply_look(&settings::Settings::load());
        let css = gtk::CssProvider::new();
        css.load_from_string(CSS);
        if let Some(d) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(
                &d,
                &css,
                gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
            );
        }
    });
    app.connect_activate(move |app| build(app, &start));
    app.run_with_args::<&str>(&[])
}

struct Entry {
    id: &'static str,
    title: &'static str,
    icon: &'static str,
}

const ENTRIES: [Entry; 7] = [
    Entry {
        id: "seats",
        title: n_("Seats"),
        icon: "video-display-symbolic",
    },
    Entry {
        id: "devices",
        title: n_("Devices"),
        icon: "input-mouse-symbolic",
    },
    Entry {
        id: "drives",
        title: n_("Drives"),
        icon: "drive-removable-media-symbolic",
    },
    Entry {
        id: "audio",
        title: n_("Sound"),
        icon: "audio-speakers-symbolic",
    },
    Entry {
        id: "people",
        title: n_("People"),
        icon: "system-users-symbolic",
    },
    Entry {
        id: "system",
        title: n_("System"),
        icon: "preferences-system-details-symbolic",
    },
    Entry {
        id: "settings",
        title: n_("Settings"),
        icon: "emblem-system-symbolic",
    },
];

fn build(app: &adw::Application, start: &Start) {
    if let Some(w) = app.active_window() {
        w.present();
        return;
    }
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title(tr("Hyprseat"))
        .default_width(1100)
        .default_height(760)
        .width_request(360)
        .height_request(400)
        .build();
    let toasts = adw::ToastOverlay::new();
    let c = Ctx::new(window.clone(), toasts.clone());

    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    let pages: Vec<(&str, gtk::Widget, Rc<dyn Page>)> = vec![
        pages::seats::new(&c),
        pages::devices::new(&c),
        pages::drives::new(&c),
        pages::audio::new(&c),
        pages::people::new(&c),
        pages::system::new(&c),
        pages::settings::new(&c),
    ];
    for (id, w, p) in pages {
        stack.add_named(&w, Some(id));
        c.pages.borrow_mut().push(p);
    }

    // the sidebar
    let list = gtk::ListBox::new();
    list.add_css_class("navigation-sidebar");
    let mut counts = Vec::new();
    for e in &ENTRIES {
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        row.set_margin_top(6);
        row.set_margin_bottom(6);
        row.set_margin_start(6);
        row.set_margin_end(6);
        row.append(&gtk::Image::from_icon_name(e.icon));
        let l = gtk::Label::new(Some(&tr(e.title)));
        l.set_xalign(0.0);
        l.set_hexpand(true);
        row.append(&l);
        let n = gtk::Label::new(None);
        n.add_css_class("dim-label");
        n.add_css_class("sidebar-count");
        row.append(&n);
        counts.push(n);
        let r = gtk::ListBoxRow::new();
        r.set_child(Some(&row));
        r.set_widget_name(e.id);
        list.append(&r);
    }
    let sidebar_view = adw::ToolbarView::new();
    let sh = adw::HeaderBar::new();
    sh.set_title_widget(Some(&adw::WindowTitle::new(&tr("Hyprseat"), "")));
    sidebar_view.add_top_bar(&sh);
    let side_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let scroll = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list)
        .build();
    side_box.append(&scroll);
    // who is using the app, at the bottom
    let who = gtk::Label::new(None);
    who.add_css_class("dim-label");
    who.add_css_class("caption");
    who.set_margin_top(8);
    who.set_margin_bottom(12);
    who.set_margin_start(18);
    who.set_xalign(0.0);
    side_box.append(&who);
    sidebar_view.set_content(Some(&side_box));

    let sidebar = adw::NavigationPage::builder()
        .title(tr("Hyprseat"))
        .child(&sidebar_view)
        .build();
    let content = adw::NavigationPage::builder()
        .title(tr("Seats"))
        .child(&stack)
        .build();
    let split = adw::NavigationSplitView::builder()
        .sidebar(&sidebar)
        .content(&content)
        .min_sidebar_width(200.0)
        .max_sidebar_width(240.0)
        .build();

    {
        let (stack, content, split) = (stack.clone(), content.clone(), split.clone());
        list.connect_row_selected(move |_, row| {
            let Some(row) = row else { return };
            let id = row.widget_name();
            stack.set_visible_child_name(&id);
            if let Some(e) = ENTRIES.iter().find(|e| e.id == id.as_str()) {
                content.set_title(&tr(e.title));
            }
            split.set_show_content(true);
        });
    }
    let first = start
        .page
        .as_deref()
        .and_then(|p| ENTRIES.iter().position(|e| e.id == p))
        .unwrap_or(0);
    list.select_row(list.row_at_index(first as i32).as_ref());

    let bp = adw::Breakpoint::new(adw::BreakpointCondition::new_length(
        adw::BreakpointConditionLengthType::MaxWidth,
        640.0,
        adw::LengthUnit::Sp,
    ));
    bp.add_setter(&split, "collapsed", Some(&true.to_value()));
    window.add_breakpoint(bp);

    toasts.set_child(Some(&split));
    window.set_content(Some(&toasts));

    *c.after.borrow_mut() = Some(Box::new(move |s| {
        let n = |v: usize| if v == 0 { String::new() } else { v.to_string() };
        counts[0].set_text(&n(if s.reached { s.seats.len() + 1 } else { 0 }));
        counts[1].set_text(&n(
            s.devices.len() + s.outputs.iter().filter(|o| o.connected).count()
        ));
        counts[2].set_text(&n(s.media.len()));
        who.set_text(&if !s.reached {
            String::new()
        } else if s.admin {
            trf!("{me} · admin", me = s.me)
        } else {
            s.me.clone()
        });
    }));

    // what changes, as the service tells
    let events = client::watch();
    {
        let c = c.clone();
        glib::spawn_future_local(async move {
            while events.recv().await.is_ok() {
                // a burst of events is one refresh: the load waits for the rest to land
                glib::timeout_future(std::time::Duration::from_millis(80)).await;
                while events.try_recv().is_ok() {}
                c.refresh();
            }
        });
    }
    c.refresh();
    window.present();
    if start.new_seat || start.seat.is_some() {
        let (c, start) = (c.clone(), start.clone());
        // once the first load is in: the steps list what is free, the seat what it has
        glib::timeout_add_local_once(std::time::Duration::from_millis(600), move || {
            if let Some(seat) = &start.seat {
                pages::seat::open(&c, seat);
            } else {
                pages::newseat::open(&c, None);
            }
        });
    }
}
