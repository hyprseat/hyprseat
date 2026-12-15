//! Settings: the app's own, each person's (language, size, colours, the tray icon, the panel), and
//! this computer's, for admins (the login screen). About Hyprseat at the bottom.

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use hyprseatd::api::Op;

use crate::i18n::{self, tr};
use crate::settings::{Settings, SIZES};
use crate::state::Snapshot;
use crate::trf;
use crate::ui::{self, Page, C};

struct SettingsPage {
    /// This computer's settings: rebuilt with each render.
    computer: gtk::Box,
}

/// Changes the saved settings with `f`; the panel of this session follows by itself.
fn change(c: &C, f: impl FnOnce(&mut Settings)) -> Settings {
    let mut s = Settings::load();
    f(&mut s);
    if let Err(e) = s.save() {
        c.toast(&ui::sentence(&e));
    }
    s
}

fn combo(title: &str, subtitle: Option<&str>, items: &[String], selected: usize) -> adw::ComboRow {
    let model = gtk::StringList::new(&items.iter().map(String::as_str).collect::<Vec<_>>());
    let r = adw::ComboRow::builder().title(title).model(&model).build();
    if let Some(s) = subtitle {
        r.set_subtitle(s);
    }
    r.set_selected(selected as u32);
    r
}

pub fn new(c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, _header, column) = ui::page(&tr("Settings"), None);
    let saved = Settings::load();

    // how the app looks: yours only
    let look = adw::PreferencesGroup::builder()
        .title(tr("Appearance"))
        .description(tr(
            "Yours only: each person who uses Hyprseat has their own.",
        ))
        .build();
    let system_name = i18n::LANGUAGES
        .iter()
        .find(|(l, _)| *l == i18n::system())
        .map(|(_, n)| *n)
        .unwrap_or("English");
    let mut languages = vec![trf!("As the system ({language})", language = system_name)];
    languages.extend(i18n::LANGUAGES.iter().map(|(_, n)| n.to_string()));
    let at = saved
        .language
        .as_deref()
        .and_then(|l| i18n::LANGUAGES.iter().position(|(c, _)| *c == l))
        .map_or(0, |i| i + 1);
    let language = combo(&tr("Language"), None, &languages, at);
    {
        let c = c.clone();
        language.connect_selected_notify(move |r| {
            let lang = (r.selected() as usize)
                .checked_sub(1)
                .and_then(|i| i18n::LANGUAGES.get(i))
                .map(|(l, _)| l.to_string());
            if Settings::load().language == lang {
                return;
            }
            change(&c, |s| s.language = lang);
            // every word again, in the new language: the app starts again where it was
            ui::restart_program(&["--page", "settings"]);
        });
    }
    look.add(&language);

    let sizes: Vec<String> = SIZES.iter().map(|n| format!("{n}%")).collect();
    let at = SIZES.iter().position(|n| *n == saved.size).unwrap_or(1);
    let size = combo(
        &tr("Size"),
        Some(&tr("Of the text, and of everything sized by it")),
        &sizes,
        at,
    );
    {
        let c = c.clone();
        size.connect_selected_notify(move |r| {
            let n = SIZES.get(r.selected() as usize).copied().unwrap_or(100);
            ui::apply_look(&change(&c, |s| s.size = n));
        });
    }
    look.add(&size);

    const STYLES: [&str; 3] = ["system", "light", "dark"];
    let styles = vec![tr("As the system"), tr("Light"), tr("Dark")];
    let at = STYLES.iter().position(|s| *s == saved.style).unwrap_or(0);
    let style = combo(&tr("Colours"), None, &styles, at);
    {
        let c = c.clone();
        style.connect_selected_notify(move |r| {
            let st = STYLES
                .get(r.selected() as usize)
                .copied()
                .unwrap_or("system");
            ui::apply_look(&change(&c, |s| s.style = st.into()));
        });
    }
    look.add(&style);
    column.append(&look);

    // the panel and its icon
    let panel = adw::PreferencesGroup::builder()
        .title(tr("Panel"))
        .description(tr("The small window of whoever sits at a seat: their USB sticks, what is shared with them, Lock and Sign out."))
        .build();
    let tray = adw::SwitchRow::builder()
        .title(tr("Icon in the bar"))
        .subtitle(tr("In the tray of your bar, if it has one: a click opens your panel, its menu Hyprseat and these settings"))
        .active(saved.tray)
        .build();
    {
        let c = c.clone();
        tray.connect_active_notify(move |r| {
            let on = r.is_active();
            change(&c, |s| s.tray = on);
        });
    }
    panel.add(&tray);
    let stick = adw::SwitchRow::builder()
        .title(tr("Show the panel when a USB stick is plugged in"))
        .subtitle(tr(
            "Otherwise it stays hidden: the icon or the apps menu opens it",
        ))
        .active(saved.panel_on_stick)
        .build();
    {
        let c = c.clone();
        stick.connect_active_notify(move |r| {
            let on = r.is_active();
            change(&c, |s| s.panel_on_stick = on);
        });
    }
    panel.add(&stick);
    let open = adw::ActionRow::builder()
        .title(tr("Open your panel"))
        .activatable(true)
        .build();
    open.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    open.connect_activated(|_| ui::open_app(&["--panel"]));
    panel.add(&open);
    column.append(&panel);

    // this computer's: rebuilt with what the service says
    let computer = gtk::Box::new(gtk::Orientation::Vertical, 24);
    column.append(&computer);

    let about = adw::PreferencesGroup::new();
    let row = adw::ActionRow::builder()
        .title(tr("About Hyprseat"))
        .subtitle(trf!("Version {v}", v = env!("CARGO_PKG_VERSION")))
        .activatable(true)
        .build();
    row.add_suffix(&gtk::Image::from_icon_name("go-next-symbolic"));
    {
        let c = c.clone();
        row.connect_activated(move |_| about_dialog(&c));
    }
    about.add(&row);
    column.append(&about);

    (
        "settings",
        view.upcast(),
        Rc::new(SettingsPage { computer }),
    )
}

fn about_dialog(c: &C) {
    let d = adw::AboutDialog::builder()
        .application_name(tr("Hyprseat"))
        .application_icon("io.github.hyprseat.Hyprseat")
        .version(env!("CARGO_PKG_VERSION"))
        .comments(tr("One computer, several seats: each with its own screens, keyboard, mouse and sound, at the same time."))
        .website("https://github.com/hyprseat/hyprseat")
        .issue_url("https://github.com/hyprseat/hyprseat/issues")
        .license_type(gtk::License::Bsd3)
        .developer_name(tr("Hyprseat’s authors"))
        .build();
    d.present(Some(&c.window));
}

impl Page for SettingsPage {
    fn render(&self, c: &C, s: &Snapshot) {
        ui::empty_box(&self.computer);
        // admins only, and only where the service looks after the login screen
        let (true, true, Some(on)) = (s.reached, s.admin, s.login_screen) else {
            return;
        };
        let g = adw::PreferencesGroup::builder()
            .title(tr("This computer"))
            .description(tr("For everyone who uses it; admins change it."))
            .build();
        let r = adw::SwitchRow::builder()
            .title(tr("The login screen lends screens"))
            .subtitle(tr("While nobody is signed in to this computer, the seats keep their screens. From the next time the login screen starts."))
            .active(on)
            .build();
        let settling = Rc::new(Cell::new(false));
        {
            let c = c.clone();
            r.connect_active_notify(move |r| {
                if settling.get() {
                    return;
                }
                let want = r.is_active();
                // shown as it is until the service says otherwise
                settling.set(true);
                r.set_active(!want);
                settling.set(false);
                if want {
                    c.confirm(
                        &tr("Put the login screen on Hyprseat?"),
                        &tr("From the next sign-out, this computer’s login screen runs on Hyprseat’s compositor and lends the seats their screens. If it ever does not start: Ctrl+Alt+F3, sign in, then sudo hyprseat login-screen off."),
                        &tr("Turn on"),
                        false,
                        |c| {
                            c.act(
                                Op::LoginScreen { on: true },
                                tr("The login screen lends screens from its next start"),
                            )
                        },
                    );
                } else {
                    c.act(
                        Op::LoginScreen { on: false },
                        tr("SDDM’s own login screen from its next start"),
                    );
                }
            });
        }
        g.add(&r);
        self.computer.append(&g);
    }
}
