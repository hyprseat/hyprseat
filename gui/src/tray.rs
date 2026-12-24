//! The icon in the bar's tray: a StatusNotifierItem (`org.kde.StatusNotifierItem`, with its menu
//! over `com.canonical.dbusmenu`), as bars with a tray show them (Waybar, Caelestia, KDE…). It
//! lives in the bridge, so it is there while the interface runs; what it is asked goes to the
//! interface as an event. A bar without a tray (or no bar) simply does not show it.
//!
//! Caelestia shows an item's menu as its own popout as the pointer passes over the icon, over our
//! panel: with Caelestia the item has no menu, and a left click opens the panel, a right click the
//! window. With the other bars a right click shows the menu.

use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gio::prelude::*;

use hyprseatd::i18n::tr;

/// What the icon asks the interface for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// The panel, shown (or hidden, if it is open), by the icon at `x`, `y` if the bar says.
    Panel(i32, i32),
    /// The window.
    Window,
    /// The window, at the settings.
    Settings,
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

/// The icon, drawn from docs/assets/logo-dark.svg (light lines: most bars are dark), as RGBA
/// (`magick tray-N.png -depth 8 rgba:tray-N.rgba`): its side, its pixels.
const PIXMAPS: [(i32, &[u8]); 6] = [
    (16, include_bytes!("../data/tray-16.rgba")),
    (22, include_bytes!("../data/tray-22.rgba")),
    (24, include_bytes!("../data/tray-24.rgba")),
    (32, include_bytes!("../data/tray-32.rgba")),
    (48, include_bytes!("../data/tray-48.rgba")),
    (64, include_bytes!("../data/tray-64.rgba")),
];

/// ARGB32, big-endian, as the specification wants it.
fn pixmaps() -> Vec<(i32, i32, Vec<u8>)> {
    PIXMAPS
        .iter()
        .map(|(side, rgba)| {
            let argb = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|&[r, g, b, a]| [a, r, g, b])
                .collect();
            (*side, *side, argb)
        })
        .collect()
}

/// The menu: id, words (None: a separator), what it does.
fn menu() -> Vec<(i32, Option<String>, Option<Action>)> {
    vec![
        (1, Some(tr("Your panel")), Some(Action::Panel(0, 0))),
        (2, Some(tr("Open Hyprseat")), Some(Action::Window)),
        (3, None, None),
        (4, Some(tr("Settings")), Some(Action::Settings)),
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

/// The program behind a bus name: its command line, as one string.
fn command_of(conn: &gio::DBusConnection, name: &str) -> Option<String> {
    let pid = conn
        .call_sync(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "GetConnectionUnixProcessID",
            Some(&(name,).to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2000,
            None::<&gio::Cancellable>,
        )
        .ok()?
        .get::<(u32,)>()?
        .0;
    let line = std::fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    Some(String::from_utf8_lossy(&line).replace('\0', " "))
}

/// Caelestia is the tray's watcher (its bar).
fn caelestia_watches(conn: &gio::DBusConnection) -> bool {
    command_of(conn, WATCHER).is_some_and(|c| c.contains("caelestia"))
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
    /// In the thread-default main context: its loop must run.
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
        // asked again whenever a watcher comes: the bar may change
        let caelestia = Rc::new(Cell::new(caelestia_watches(conn)));

        let a = act.clone();
        let c = caelestia.clone();
        let menuless = caelestia.clone();
        let id = conn
            .register_object(ITEM_PATH, &item_iface)
            .method_call(move |_, _, _, _, method, params, inv| {
                let (x, y) = params.get::<(i32, i32)>().unwrap_or((0, 0));
                match method {
                    "Activate" => a(Action::Panel(x, y)),
                    "SecondaryActivate" => a(Action::Window),
                    // with a menu the bar shows it itself; without one, the window
                    "ContextMenu" if c.get() => a(Action::Window),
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
                // "/": no menu (Caelestia)
                "Menu" => glib::variant::ObjectPath::try_from(if menuless.get() {
                    "/"
                } else {
                    MENU_PATH
                })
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
                // what it asks is a line to the interface: nothing keeps the bar waiting
                let clicked = |id: i32| {
                    if let Some((_, _, Some(action))) =
                        menu().into_iter().find(|(i, _, _)| *i == id)
                    {
                        a(action);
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
        let owned = Rc::new(Cell::new(false));
        let watching = Rc::new(Cell::new(false));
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
                caelestia.set(caelestia_watches(&c));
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

/// The loop the icon runs in, while it is there.
static RUNNING: std::sync::Mutex<Option<glib::MainLoop>> = std::sync::Mutex::new(None);

/// The icon on (in a thread of its own, with its own main loop) or off; `act` gets what it asks.
pub fn set(on: bool, act: impl Fn(Action) + Send + 'static) -> Result<(), String> {
    let mut running = RUNNING.lock().unwrap();
    if !on {
        if let Some(l) = running.take() {
            l.quit();
        }
        return Ok(());
    }
    if running.is_some() {
        return Ok(());
    }
    let ctx = glib::MainContext::new();
    let main = glib::MainLoop::new(Some(&ctx), false);
    let (tx, rx) = std::sync::mpsc::channel();
    {
        let main = main.clone();
        std::thread::spawn(move || {
            let r = ctx.with_thread_default(|| {
                let conn = gio::bus_get_sync(gio::BusType::Session, None::<&gio::Cancellable>)
                    .map_err(|e| e.to_string())?;
                let tray = Tray::start(&conn, Rc::new(act))?;
                let _ = tx.send(Ok(()));
                main.run();
                drop(tray);
                // what the drop asked of the bus goes out before the thread ends
                let _ = conn.flush_sync(None::<&gio::Cancellable>);
                Ok::<(), String>(())
            });
            match r {
                Ok(Err(e)) => {
                    let _ = tx.send(Err(e));
                }
                Err(e) => {
                    let _ = tx.send(Err(e.to_string()));
                }
                Ok(Ok(())) => {}
            }
        });
    }
    rx.recv().map_err(|e| e.to_string())??;
    *running = Some(main);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_icon_as_argb() {
        let p = pixmaps();
        assert_eq!(p.len(), 6);
        for (w, h, data) in &p {
            assert_eq!(*w, *h);
            assert_eq!(data.len(), (*w * *h * 4) as usize);
        }
        // something drawn, with alpha first
        let (_, _, data) = &p[5];
        assert!(data.as_chunks::<4>().0.iter().any(|px| px[0] == 255));
    }

    #[test]
    fn the_menu_reads() {
        let l = layout();
        assert_eq!(l.n_children(), 3);
        assert_eq!(l.child_value(2).n_children(), menu().len());
        assert_eq!(
            props(3).get("type").and_then(|v| v.str()),
            Some("separator")
        );
    }
}
