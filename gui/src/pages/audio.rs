//! Sound: where the sound of each screen plays, and sending it elsewhere.

use std::rc::Rc;

use adw::prelude::*;
use hyprseatd::api::Op;

use crate::i18n::tr;
use crate::state::{self, Snapshot};
use crate::trf;
use crate::ui::{self, Page, C};

struct Audio {
    column: gtk::Box,
}

pub fn new(_c: &C) -> (&'static str, gtk::Widget, Rc<dyn Page>) {
    let (view, _header, column) = ui::page(&tr("Sound"), None);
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
            .title(tr("Speakers of the screens"))
            .description(
                tr("A screen’s sound plays where the screen is, unless you send it to another seat: then until that seat stops."),
            )
            .build();
        if !s.sound {
            g.add(
                &adw::ActionRow::builder()
                    .title(tr("Hyprseat’s sound service is not running"))
                    .subtitle(tr(
                        "The screens’ speakers belong to your desktop, as without Hyprseat",
                    ))
                    .build(),
            );
        } else if s.audio.is_empty() {
            g.add(
                &adw::ActionRow::builder()
                    .title(tr("No screen has speakers"))
                    .build(),
            );
        }
        for a in &s.audio {
            let o = s.output(&a.output);
            let plays = match a.to.as_str() {
                "seat0" => tr("your desktop"),
                "nobody" => tr("nobody: its seat shows the login screen"),
                t => t.to_string(),
            };
            let r = adw::ComboRow::builder()
                .title(
                    o.map(state::screen_name)
                        .unwrap_or_else(|| a.output.clone()),
                )
                .subtitle(trf!(
                    "{output} · plays on {plays}",
                    output = a.output,
                    plays = plays
                ))
                .build();
            // the screen's own seat first, then everyone
            let mut keys: Vec<Option<String>> = vec![None, Some("seat0".into())];
            let mut labels = vec![tr("With its screen"), tr("Your desktop")];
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
                        None => tr("Sound follows its screen"),
                        Some(t) if t == "seat0" => tr("Sound plays on your desktop"),
                        Some(t) => trf!("Sound plays on {t}", t = t),
                    },
                );
            });
            g.add(&r);
        }
        self.column.append(&g);
    }
}
