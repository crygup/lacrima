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

pub fn row(label: &str) -> egui::Button<'_> {
    egui::Button::selectable(false, label).min_size(egui::vec2(MENU_WIDTH, 30.0))
}

fn submenu(ui: &mut egui::Ui, label: &str, body: impl FnOnce(&mut egui::Ui)) {
    use egui::containers::menu::SubMenuButton;
    SubMenuButton::from_button(row(label).right_text(SubMenuButton::RIGHT_ARROW)).ui(ui, |ui| {
        menu_style(ui, false);
        body(ui);
    });
}

pub(crate) fn bookmark_menu(
    ui: &mut egui::Ui,
    bookmarks: &[Listing],
    folders: &crate::cloud::BookmarkFolders,
    m: &Listing,
    context: bool,
) -> Option<CatalogAction> {
    let marked = bookmarks
        .iter()
        .find(|saved| saved.origin.matches(&m.origin));
    let toggle = if marked.is_some() {
        "Remove bookmark"
    } else {
        "Bookmark"
    };
    if folders.paths.is_empty() {
        let clicked = if context {
            ui.add(row(toggle)).clicked()
        } else {
            crate::online_view::icon_action(ui, toggle, Some(marked.is_some()))
        };
        if clicked {
            if context {
                ui.close_kind(egui::UiKind::Menu);
            }
            return Some(CatalogAction::Bookmark(m.clone()));
        }
        return None;
    }
    let mut action = None;
    let items = |ui: &mut egui::Ui| {
        menu_style(ui, false);
        if ui.add(row(toggle)).clicked() {
            action = Some(CatalogAction::Bookmark(m.clone()));
            ui.close_kind(egui::UiKind::Menu);
        }
        ui.separator();
        let current = marked.map(|saved| folders.location(saved));
        crate::scroll::show(egui::ScrollArea::vertical()
            .max_height(280.)
            , ui, |ui| {
                if current.is_some_and(|n| n > 1) && ui.add(row("Unfiled")).clicked() {
                    action = Some(CatalogAction::FileBookmark(m.clone(), 1));
                    ui.close_kind(egui::UiKind::Menu);
                }
                for (path, &id) in &folders.paths {
                    if ui
                        .add_enabled(current != Some(id), row(path).truncate())
                        .on_hover_text(path)
                        .clicked()
                    {
                        action = Some(CatalogAction::FileBookmark(m.clone(), id));
                        ui.close_kind(egui::UiKind::Menu);
                    }
                }
            });
    };
    if context {
        submenu(ui, "Bookmark", items);
    } else {
        crate::dropdown::menu(&ui.button("Bookmark")).show(items);
    }
    action
}

pub fn menu(
    ui: &mut egui::Ui,
    m: &Listing,
    bookmarks: &[Listing],
    folders: &crate::cloud::BookmarkFolders,
    r: &Rules,
    packs: &[crate::modpacks::Pack],
    package: Option<&str>,
    busy: bool,
    installed: bool,
    action: &mut Option<CatalogAction>,
) {
    menu_style(ui, false);
    let link = m.mod_page();
    if ui
        .add_enabled(link.is_some() || !busy, row("Copy link to mod"))
        .clicked()
    {
        if let Some(link) = link {
            ui.ctx().copy_text(link);
        } else {
            *action = Some(CatalogAction::ResolveModLink(m.clone()));
        }
        ui.close();
    }
    if busy {
        ui.disable();
    }
    if ui
        .add_enabled(!installed && m.downloadable, row("Download mod"))
        .on_disabled_hover_text(if installed {
            "Already installed in this profile."
        } else {
            "No download available."
        })
        .clicked()
    {
        *action = Some(CatalogAction::Install(m.clone()));
        ui.close();
    }
    ui.separator();
    if let Some(change) = bookmark_menu(ui, bookmarks, folders, m, true) {
        *action = Some(change);
    }
    if m.origin.available() {
        let mut entry = crate::modpacks::Entry::from_listing(m);
        if let Some(package) = package {
            entry.package = Some(package.to_owned());
        }
        submenu(ui, "Add to modpack", |ui| {
            if ui.add(row("New Modpack")).clicked() {
                *action = Some(CatalogAction::AddToPack(None, entry.clone()));
                ui.close_kind(egui::UiKind::Menu);
            }
            if !packs.is_empty() {
                ui.separator();
            }
            crate::scroll::show(egui::ScrollArea::vertical()
                .max_height(280.)
                , ui, |ui| {
                    for pack in packs {
                        let added = pack
                            .mods
                            .iter()
                            .any(|item| item.origin().matches(&entry.origin()));
                        if ui
                            .add_enabled(!added, row(&pack.title).truncate())
                            .on_hover_text(&pack.title)
                            .clicked()
                        {
                            *action = Some(CatalogAction::AddToPack(
                                Some(pack.key.clone()),
                                entry.clone(),
                            ));
                            ui.close_kind(egui::UiKind::Menu);
                        }
                    }
                });
        });
    }
    let o = &m.origin;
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
        crate::scroll::show(egui::ScrollArea::vertical().max_height(h), ui, |ui| {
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
