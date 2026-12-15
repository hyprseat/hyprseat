//! The icon in the bar's tray: a StatusNotifierItem (`org.kde.StatusNotifierItem`, with its menu
//! over `com.canonical.dbusmenu`), as bars with a tray show them (Waybar, Caelestia, KDE…). A click
//! opens the panel; the menu also opens Hyprseat and its settings. It lives in the panel, which
//! runs in every session; a bar without a tray (or no bar) simply does not show it.

use std::collections::HashMap;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::i18n::tr;

/// What the icon asks the panel for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The panel, shown (or hidden, if it is the window in front).
    Panel,
    /// Hyprseat's app.
    App,
    /// The app's settings.
    Settings,
    /// No more icon (the settings say so from then on).
    Hide,
}

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";

const ITEM_XML: &str = r#"<node>
<interface name="org.kde.StatusNotifierItem">
  <property name="Category" type="s" access="read"/>
  <property name="Id" type="s" access="read"/>
  <property name="Title" type="s" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="WindowId" type="i" access="read"/>
  <property name="IconName" type="s" access="read"/>
  <property name="IconPixmap" type="a(iiay)" access="read"/>
  <property name="IconThemePath" type="s" access="read"/>
  <property name="OverlayIconName" type="s" access="read"/>
  <property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
  <property name="AttentionIconName" type="s" access="read"/>
  <property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
  <property name="AttentionMovieName" type="s" access="read"/>
  <property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
  <property name="ItemIsMenu" type="b" access="read"/>
  <property name="Menu" type="o" access="read"/>
  <method name="ContextMenu"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
  <method name="Activate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
  <method name="SecondaryActivate"><arg name="x" type="i" direction="in"/><arg name="y" type="i" direction="in"/></method>
  <method name="Scroll"><arg name="delta" type="i" direction="in"/><arg name="orientation" type="s" direction="in"/></method>
  <signal name="NewTitle"/>
  <signal name="NewIcon"/>
  <signal name="NewAttentionIcon"/>
  <signal name="NewOverlayIcon"/>
  <signal name="NewToolTip"/>
  <signal name="NewStatus"><arg name="status" type="s"/></signal>
</interface>
</node>"#;

const MENU_XML: &str = r#"<node>
<interface name="com.canonical.dbusmenu">
  <property name="Version" type="u" access="read"/>
  <property name="TextDirection" type="s" access="read"/>
  <property name="Status" type="s" access="read"/>
  <property name="IconThemePath" type="as" access="read"/>
  <method name="GetLayout">
    <arg type="i" name="parentId" direction="in"/>
    <arg type="i" name="recursionDepth" direction="in"/>
    <arg type="as" name="propertyNames" direction="in"/>
    <arg type="u" name="revision" direction="out"/>
    <arg type="(ia{sv}av)" name="layout" direction="out"/>
  </method>
  <method name="GetGroupProperties">
    <arg type="ai" name="ids" direction="in"/>
    <arg type="as" name="propertyNames" direction="in"/>
    <arg type="a(ia{sv})" name="properties" direction="out"/>
  </method>
  <method name="GetProperty">
    <arg type="i" name="id" direction="in"/>
    <arg type="s" name="name" direction="in"/>
    <arg type="v" name="value" direction="out"/>
  </method>
  <method name="Event">
    <arg type="i" name="id" direction="in"/>
    <arg type="s" name="eventId" direction="in"/>
    <arg type="v" name="data" direction="in"/>
    <arg type="u" name="timestamp" direction="in"/>
  </method>
  <method name="EventGroup">
    <arg type="a(isvu)" name="events" direction="in"/>
    <arg type="ai" name="idErrors" direction="out"/>
  </method>
  <method name="AboutToShow">
    <arg type="i" name="id" direction="in"/>
    <arg type="b" name="needUpdate" direction="out"/>
  </method>
  <method name="AboutToShowGroup">
    <arg type="ai" name="ids" direction="in"/>
    <arg type="ai" name="updatesNeeded" direction="out"/>
    <arg type="ai" name="idErrors" direction="out"/>
  </method>
  <signal name="ItemsPropertiesUpdated">
    <arg type="a(ia{sv})" name="updatedProps"/>
    <arg type="a(ia{sas})" name="removedProps"/>
  </signal>
  <signal name="LayoutUpdated"><arg type="u" name="revision"/><arg type="i" name="parent"/></signal>
  <signal name="ItemActivationRequested"><arg type="i" name="id"/><arg type="u" name="timestamp"/></signal>
</interface>
</node>"#;

/// The icon, drawn from docs/assets/logo-dark.svg (light lines: most bars are dark).
const PIXMAPS: [&[u8]; 6] = [
    include_bytes!("../data/tray-16.png"),
    include_bytes!("../data/tray-22.png"),
    include_bytes!("../data/tray-24.png"),
    include_bytes!("../data/tray-32.png"),
    include_bytes!("../data/tray-48.png"),
    include_bytes!("../data/tray-64.png"),
];

/// The menu: id, words (None: a separator), what it does.
fn menu() -> Vec<(i32, Option<String>, Option<Action>)> {
    vec![
        (1, Some(tr("Your panel")), Some(Action::Panel)),
        (2, Some(tr("Open Hyprseat")), Some(Action::App)),
        (3, Some(tr("Settings")), Some(Action::Settings)),
        (4, None, None),
        (5, Some(tr("Hide this icon")), Some(Action::Hide)),
    ]
}

type Props = HashMap<String, glib::Variant>;

fn props(id: i32) -> Props {
    let mut p = Props::new();
    if id == 0 {
        p.insert("children-display".into(), "submenu".to_variant());
        return p;
    }
    if let Some((_, words, _)) = menu().into_iter().find(|(i, _, _)| *i == id) {
        match words {
            Some(w) => {
                p.insert("label".into(), w.to_variant());
            }
            None => {
                p.insert("type".into(), "separator".to_variant());
            }
        }
    }
    p
}

fn layout() -> glib::Variant {
    let children: Vec<glib::Variant> = menu()
        .iter()
        .map(|(id, _, _)| (*id, props(*id), Vec::<glib::Variant>::new()).to_variant())
        .collect();
    (0i32, props(0), children).to_variant()
}

/// ARGB32, big-endian, as the specification wants it.
fn pixmaps() -> Vec<(i32, i32, Vec<u8>)> {
    PIXMAPS
        .iter()
        .filter_map(|png| {
            let t = gdk::Texture::from_bytes(&glib::Bytes::from_static(png)).ok()?;
            let (w, h) = (t.width(), t.height());
            let stride = w as usize * 4;
            let mut bgra = vec![0u8; stride * h as usize];
            // GDK_MEMORY_DEFAULT: B, G, R, A premultiplied, in memory order
            t.download(&mut bgra, stride);
            let argb = bgra
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[b, g, r, a]| {
                    // not premultiplied any more
                    let un = |c: u8| {
                        (c as u32 * 255)
                            .checked_div(a as u32)
                            .map_or(0, |v| v.min(255) as u8)
                    };
                    [a, un(r), un(g), un(b)]
                })
                .collect();
            Some((w, h, argb))
        })
        .collect()
}

/// The icon while it is there: dropped, it leaves the tray.
pub struct Tray {
    conn: gio::DBusConnection,
    registrations: Vec<gio::RegistrationId>,
    owner: Option<gio::OwnerId>,
    watcher: Option<gio::WatcherId>,
}

impl Tray {
    /// Puts the icon in the session's tray (now, or when a tray comes); `act` does what it asks.
    pub fn start(conn: &gio::DBusConnection, act: Rc<dyn Fn(Action)>) -> Result<Tray, String> {
        let item = gio::DBusNodeInfo::for_xml(ITEM_XML).map_err(|e| e.to_string())?;
        let menu_info = gio::DBusNodeInfo::for_xml(MENU_XML).map_err(|e| e.to_string())?;
        let item_iface = item
            .lookup_interface("org.kde.StatusNotifierItem")
            .ok_or("no item interface")?;
        let menu_iface = menu_info
            .lookup_interface("com.canonical.dbusmenu")
            .ok_or("no menu interface")?;
        let icons = pixmaps();
        let mut tray = Tray {
            conn: conn.clone(),
            registrations: Vec::new(),
            owner: None,
            watcher: None,
        };

        let a = act.clone();
        let id = conn
            .register_object(ITEM_PATH, &item_iface)
            .method_call(move |_, _, _, _, method, _, inv| {
                match method {
                    "Activate" => a(Action::Panel),
                    "SecondaryActivate" => a(Action::App),
                    // the bar shows the menu itself (Menu); the rest has nothing to do
                    _ => {}
                }
                inv.return_value(None);
            })
            .property(move |_, _, _, _, name| match name {
                "Category" => "ApplicationStatus".to_variant(),
                "Id" => "hyprseat".to_variant(),
                "Title" => tr("Hyprseat").to_variant(),
                "Status" => "Active".to_variant(),
                "WindowId" => 0i32.to_variant(),
                "IconPixmap" => icons.to_variant(),
                "OverlayIconPixmap" | "AttentionIconPixmap" => {
                    Vec::<(i32, i32, Vec<u8>)>::new().to_variant()
                }
                "ToolTip" => (
                    "",
                    Vec::<(i32, i32, Vec<u8>)>::new(),
                    tr("Hyprseat"),
                    tr("Your seat’s panel"),
                )
                    .to_variant(),
                "ItemIsMenu" => false.to_variant(),
                "Menu" => glib::variant::ObjectPath::try_from(MENU_PATH)
                    .expect("a valid path")
                    .to_variant(),
                // IconName, IconThemePath, OverlayIconName, AttentionIconName, AttentionMovieName
                _ => "".to_variant(),
            })
            .build()
            .map_err(|e| e.to_string())?;
        tray.registrations.push(id);

        let a = act.clone();
        let id = conn
            .register_object(MENU_PATH, &menu_iface)
            .method_call(move |_, _, _, _, method, params, inv| {
                let clicked = |id: i32| {
                    if let Some((_, _, Some(action))) =
                        menu().into_iter().find(|(i, _, _)| *i == id)
                    {
                        // after the reply: the bar is not kept waiting on a window
                        let a = a.clone();
                        glib::idle_add_local_once(move || a(action));
                    }
                };
                let reply: Option<glib::Variant> = match method {
                    // the layout as a structure, not boxed in a variant
                    "GetLayout" => Some(glib::Variant::tuple_from_iter([
                        1u32.to_variant(),
                        layout(),
                    ])),
                    "GetGroupProperties" => {
                        let (ids, _names) =
                            params.get::<(Vec<i32>, Vec<String>)>().unwrap_or_default();
                        let all: Vec<i32> = if ids.is_empty() {
                            std::iter::once(0)
                                .chain(menu().iter().map(|(i, _, _)| *i))
                                .collect()
                        } else {
                            ids
                        };
                        let out: Vec<(i32, Props)> =
                            all.into_iter().map(|i| (i, props(i))).collect();
                        Some((out,).to_variant())
                    }
                    "GetProperty" => {
                        let (id, name) = params.get::<(i32, String)>().unwrap_or_default();
                        let v = props(id).remove(&name).unwrap_or_else(|| "".to_variant());
                        Some((v,).to_variant())
                    }
                    "Event" => {
                        if let Some((id, event, _, _)) =
                            params.get::<(i32, String, glib::Variant, u32)>()
                        {
                            if event == "clicked" {
                                clicked(id);
                            }
                        }
                        None
                    }
                    "EventGroup" => {
                        if let Some((events,)) =
                            params.get::<(Vec<(i32, String, glib::Variant, u32)>,)>()
                        {
                            for (id, event, _, _) in events {
                                if event == "clicked" {
                                    clicked(id);
                                }
                            }
                        }
                        Some((Vec::<i32>::new(),).to_variant())
                    }
                    "AboutToShow" => Some((false,).to_variant()),
                    "AboutToShowGroup" => Some((Vec::<i32>::new(), Vec::<i32>::new()).to_variant()),
                    _ => None,
                };
                inv.return_value(reply.as_ref());
            })
            .property(|_, _, _, _, name| match name {
                "Version" => 3u32.to_variant(),
                "TextDirection" => "ltr".to_variant(),
                "Status" => "normal".to_variant(),
                _ => Vec::<String>::new().to_variant(),
            })
            .build()
            .map_err(|e| e.to_string())?;
        tray.registrations.push(id);

        // a name of the usual form, told to the tray's watcher whenever one is there
        let name = format!("org.kde.StatusNotifierItem-{}-1", std::process::id());
        let owned = Rc::new(std::cell::Cell::new(false));
        let watching = Rc::new(std::cell::Cell::new(false));
        let register = {
            let name = name.clone();
            move |c: &gio::DBusConnection| {
                c.call(
                    Some(WATCHER),
                    "/StatusNotifierWatcher",
                    WATCHER,
                    "RegisterStatusNotifierItem",
                    Some(&(name.as_str(),).to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    -1,
                    None::<&gio::Cancellable>,
                    |r| {
                        if let Err(e) = r {
                            eprintln!("hyprseat-app: the tray: {e}");
                        }
                    },
                );
            }
        };
        {
            let (owned, watching, register) = (owned.clone(), watching.clone(), register.clone());
            tray.owner = Some(gio::bus_own_name_on_connection(
                conn,
                &name,
                gio::BusNameOwnerFlags::NONE,
                move |c, _| {
                    owned.set(true);
                    if watching.get() {
                        register(&c);
                    }
                },
                |_, _| {},
            ));
        }
        tray.watcher = Some(gio::bus_watch_name_on_connection(
            conn,
            WATCHER,
            gio::BusNameWatcherFlags::NONE,
            move |c, _, _| {
                watching.set(true);
                if owned.get() {
                    register(&c);
                }
            },
            |_, _| {},
        ));
        Ok(tray)
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        for id in self.registrations.drain(..) {
            let _ = self.conn.unregister_object(id);
        }
        if let Some(o) = self.owner.take() {
            gio::bus_unown_name(o);
        }
        if let Some(w) = self.watcher.take() {
            gio::bus_unwatch_name(w);
        }
    }
}
