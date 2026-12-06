use crate::{
    cloud::{Link, Rules, Site, author_key, mod_key},
    online::Listing,
    online_view::CatalogAction,
};
use eframe::egui;
pub enum Change {
    Hide(Link),
    Unhide(String),
    Block(Site, String),
    Unblock(String),
}
impl Change {
    pub fn apply(self, r: &mut Rules) {
        match self {
            Self::Hide(m) => {
                r.hidden.insert(mod_key(m.site, &m.id, m.gamebanana), m);
            }
            Self::Unhide(k) => {
                r.hidden.remove(&k);
            }
            Self::Block(site, a) => {
                r.authors.insert(author_key(site, &a), (site, a));
            }
            Self::Unblock(k) => {
                r.authors.remove(&k);
            }
        }
    }
}
pub fn excluded(r: &Rules, m: &Listing) -> bool {
    let o = &m.origin;
    (!r.hidden.is_empty() && r.hidden.contains_key(&mod_key(o.site, &o.id, o.gamebanana)))
        || (!r.authors.is_empty()
            && m.author
                .as_deref()
                .is_some_and(|a| r.authors.contains_key(&author_key(o.site, a))))
}
const MENU_WIDTH: f32 = 166.0;

pub fn menu_style(ui: &mut egui::Ui, busy: bool) {
    if busy {
        ui.disable();
    }
    ui.set_width(MENU_WIDTH);
    ui.spacing_mut().item_spacing.y = 3.0;
    ui.spacing_mut().button_padding = egui::vec2(10.0, 5.0);
}

pub fn row(label: &'static str) -> egui::Button<'static> {
    egui::Button::selectable(false, label).min_size(egui::vec2(MENU_WIDTH, 30.0))
}

pub fn menu(
    ui: &mut egui::Ui,
    m: &Listing,
    bookmarks: &[Listing],
    r: &Rules,
    busy: bool,
    action: &mut Option<CatalogAction>,
) {
    menu_style(ui, busy);
    let o = &m.origin;
    let marked = bookmarks.iter().any(|b| b.origin.matches(o));
    if ui
        .add(row(if marked {
            "Remove bookmark"
        } else {
            "Bookmark"
        }))
        .clicked()
    {
        *action = Some(CatalogAction::Bookmark(m.clone()));
        ui.close();
    }
    if ui
        .add(row(if marked {
            "Move to folder"
        } else {
            "Bookmark in folder"
        }))
        .clicked()
    {
        *action = Some(CatalogAction::ChooseFolder(m.clone()));
        ui.close();
    }
    ui.separator();
    let key = mod_key(o.site, &o.id, o.gamebanana);
    let hidden = r.hidden.contains_key(&key);
    if ui
        .add(row(if hidden { "Unhide mod" } else { "Hide mod" }))
        .on_hover_text("Changes visibility in Online Mods.")
        .clicked()
    {
        *action = Some(CatalogAction::Rule(if hidden {
            Change::Unhide(key)
        } else {
            Change::Hide(Link::listing(m))
        }));
        ui.close();
    }
    if let Some(a) = m
        .author
        .as_deref()
        .filter(|a| !a.trim().is_empty() && a.len() <= 512 && !a.chars().any(char::is_control))
    {
        let key = author_key(o.site, a);
        let blocked = r.authors.contains_key(&key);
        if ui
            .add(row(if blocked {
                "Unblock author"
            } else {
                "Block author"
            }))
            .on_hover_text(format!("{a} on {}", o.site.label()))
            .clicked()
        {
            *action = Some(CatalogAction::Rule(if blocked {
                Change::Unblock(key)
            } else {
                Change::Block(o.site, a.into())
            }));
            ui.close();
        }
    } else {
        ui.add_enabled(false, row("Block author"))
            .on_disabled_hover_text("The source has not supplied an author.");
    }
}

pub fn manage(ctx: &egui::Context, open: &mut bool, r: &Rules, busy: bool) -> Option<Change> {
    if r.empty() {
        *open = false;
        return None;
    }
    let mut change = None;
    let dialog = crate::profile_modal(ctx, "hidden mods").show(ctx, |ui| {
        crate::profile_modal_size(ui);
        ui.horizontal(|ui| {
            ui.heading("Hidden in Online Mods");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("×").on_hover_text("Close").clicked() {
                    ui.close();
                }
            });
        });
        let h = (ctx.content_rect().height() - 170.).clamp(150., 560.);
        ui.set_max_height(h + 95.);
        egui::ScrollArea::vertical().max_height(h).show(ui, |ui| {
            let entry = |ui: &mut egui::Ui, title: &str, site: Site, button: &str| {
                ui.allocate_ui_with_layout(
                    egui::vec2(ui.available_width(), 32.),
                    egui::Layout::right_to_left(egui::Align::Center),
                    |ui| {
                        let clicked = ui.add_enabled(!busy, egui::Button::new(button)).clicked();
                        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                            ui.add(
                                egui::Label::new(format!("{title}  ·  {}", site.label()))
                                    .truncate(),
                            )
                            .on_hover_text(title);
                        });
                        clicked
                    },
                )
                .inner
            };
            if !r.hidden.is_empty() {
                ui.separator();
                ui.strong("Hidden mods");
                for (k, m) in &r.hidden {
                    if entry(ui, &m.name, m.site, "Unhide") {
                        change = Some(Change::Unhide(k.clone()));
                    }
                }
            }
            if !r.authors.is_empty() {
                ui.separator();
                ui.strong("Blocked authors");
                for (k, (s, a)) in &r.authors {
                    if entry(ui, a, *s, "Unblock") {
                        change = Some(Change::Unblock(k.clone()));
                    }
                }
            }
        });
    });
    if dialog.should_close() {
        *open = false;
    }
    change
}
