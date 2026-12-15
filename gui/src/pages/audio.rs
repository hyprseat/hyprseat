//! Sound: where the sound of each screen plays, and sending it elsewhere.

use std::rc::Rc;

use adw::prelude::*;
use hyprseatd::api::Op;

use crate::state::{self, Snapshot};
use crate::ui::{self, Page, C};

struct Audio {
    column: gtk::Box,
}

pub fn new(_c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, _header, column) = ui::page("Sound", None);
    let body = gtk::Box::new(gtk::Orientation::Vertical, 24);
    column.append(&body);
    ("audio", view.upcast(), Rc::new(Audio { column: body }))
}

impl Page for Audio {
    fn render(&self, c: &C, s: &Snapshot) {
        ui::empty_box(&self.column);
        if !s.reached {
            return;
        }
        let g = adw::PreferencesGroup::builder()
            .title("Speakers of the screens")
            .description(
                "A screen’s sound plays where the screen is, unless you send it to another seat: then until that seat stops.",
            )
            .build();
        if !s.sound {
            g.add(
                &adw::ActionRow::builder()
                    .title("Hyprseat’s sound service is not running")
                    .subtitle("The screens’ speakers belong to your desktop, as without Hyprseat")
                    .build(),
            );
        } else if s.audio.is_empty() {
            g.add(
                &adw::ActionRow::builder()
                    .title("No screen has speakers")
                    .build(),
            );
        }
        for a in &s.audio {
            let o = s.output(&a.output);
            let plays = match a.to.as_str() {
                "seat0" => "your desktop",
                "nobody" => "nobody: its seat shows the login screen",
                t => t,
            };
            let r = adw::ComboRow::builder()
                .title(
                    o.map(state::screen_name)
                        .unwrap_or_else(|| a.output.clone()),
                )
                .subtitle(format!("{} · plays on {plays}", a.output))
                .build();
            // the screen's own seat first, then everyone
            let mut keys: Vec<Option<String>> = vec![None, Some("seat0".into())];
            let mut labels = vec!["With its screen".to_string(), "Your desktop".to_string()];
            for st in s.numbered() {
                keys.push(Some(st.seat.clone()));
                labels.push(st.seat.clone());
            }
            let refs: Vec<&str> = labels.iter().map(String::as_str).collect();
            r.set_model(Some(&gtk::StringList::new(&refs)));
            let at = if a.detached {
                keys.iter()
                    .position(|k| k.as_deref() == Some(a.to.as_str()))
                    .unwrap_or(0)
            } else {
                0
            };
            r.set_selected(at as u32);
            r.set_sensitive(s.admin);
            let (c2, out) = (c.clone(), a.output.clone());
            r.connect_selected_notify(move |r| {
                let i = r.selected() as usize;
                if i == at {
                    return;
                }
                let to = keys.get(i).cloned().flatten();
                c2.act(
                    Op::Audio {
                        output: Some(out.clone()),
                        to: to.clone(),
                    },
                    match &to {
                        None => "Sound follows its screen".to_string(),
                        Some(t) if t == "seat0" => "Sound plays on your desktop".to_string(),
                        Some(t) => format!("Sound plays on {t}"),
                    },
                );
            });
            g.add(&r);
        }
        self.column.append(&g);
    }
}
