use crate::{
    cloud::{BookmarkFolders, FolderIcon, FolderStyle, mod_key},
    deadlock::Library,
    online::Listing,
    wardrobe::Kind,
};
use eframe::egui::{self, Align, Button, Color32, Layout, Pos2, Ui, vec2};
use std::collections::BTreeSet;

const ALL: usize = 0;
const UNFILED: usize = 1;

fn key(row: &Listing) -> String {
    let o = &row.origin;
    mod_key(o.site, &o.id, o.gamebanana)
}

impl Library {
    fn folder_style(&self, id: usize) -> FolderStyle {
        self.folder_styles
            .get(&id.to_string())
            .copied()
            .unwrap_or_default()
    }

    fn delete_folder(&mut self, id: usize) -> usize {
        for child in self.bookmark_folders.branch(id) {
            self.folder_styles.remove(&child.to_string());
        }
        self.bookmark_folders.delete(id)
    }

    pub fn toggle_bookmark(&mut self, row: Listing) {
        if let Some(i) = self
            .bookmarks
            .iter()
            .position(|b| b.origin.matches(&row.origin))
        {
            let removed = self.bookmarks.remove(i);
            self.bookmark_folders.assigned.remove(&key(&removed));
        } else {
            self.bookmarks.push(row);
        }
    }

    fn file_bookmark(&mut self, row: &Listing, folder: usize) {
        let id = if let Some(saved) = self
            .bookmarks
            .iter()
            .find(|b| b.origin.matches(&row.origin))
        {
            key(saved)
        } else {
            self.bookmarks.push(row.clone());
            key(row)
        };
        if folder == UNFILED {
            self.bookmark_folders.assigned.remove(&id);
        } else {
            self.bookmark_folders.assigned.insert(id, folder);
        }
    }
}

impl BookmarkFolders {
    pub fn location(&self, row: &Listing) -> usize {
        self.assigned.get(&key(row)).copied().unwrap_or(UNFILED)
    }

    fn path(&self, id: usize) -> Option<&str> {
        self.paths
            .iter()
            .find_map(|(p, &n)| (id == n).then_some(p.as_str()))
    }

    fn parent(&self, id: usize) -> usize {
        self.path(id)
            .and_then(|p| p.rsplit_once('/'))
            .and_then(|(parent, _)| self.paths.get(parent))
            .copied()
            .unwrap_or(ALL)
    }

    pub fn label(&self, id: usize) -> String {
        if id == UNFILED {
            return "Unfiled".into();
        }
        self.path(id).unwrap_or("All bookmarks").replace('/', " / ")
    }

    pub fn branch(&self, id: usize) -> BTreeSet<usize> {
        let mut ids = BTreeSet::from([id]);
        if let Some(path) = self.path(id) {
            let prefix = format!("{path}/");
            ids.extend(
                self.paths
                    .iter()
                    .filter(|(p, _)| p.starts_with(&prefix))
                    .map(|(_, &n)| n),
            );
        }
        ids
    }

    fn edit(
        &mut self,
        current: Option<usize>,
        parent: usize,
        name: &str,
    ) -> Result<usize, &'static str> {
        let name = name.trim();
        if name.is_empty()
            || name.chars().count() > 64
            || name.chars().any(char::is_control)
            || name.contains(['/', '\\'])
            || matches!(name, "." | "..")
        {
            return Err("Choose a name of up to 64 characters without slashes.");
        }
        let path = if parent == ALL {
            if name.eq_ignore_ascii_case("All bookmarks") || name.eq_ignore_ascii_case("Unfiled") {
                return Err("Choose a different folder name.");
            }
            name.to_owned()
        } else {
            let base = self
                .path(parent)
                .ok_or("Choose an existing parent folder.")?;
            format!("{base}/{name}")
        };
        let folded = path.to_lowercase();
        if self
            .paths
            .iter()
            .any(|(p, &n)| Some(n) != current && p.to_lowercase() == folded)
        {
            return Err("A folder with this name already exists here.");
        }
        let id = if let Some(id) = current {
            let old = self.path(id).ok_or("This folder no longer exists.")?;
            let branch = self.branch(id);
            if branch.contains(&parent) {
                return Err("Choose a parent outside this folder.");
            }
            self.paths = self
                .paths
                .iter()
                .map(|(p, &n)| {
                    let name = if branch.contains(&n) {
                        p.replacen(old, &path, 1)
                    } else {
                        p.clone()
                    };
                    (name, n)
                })
                .collect();
            id
        } else {
            if self.paths.len() >= Self::LIMIT {
                return Err("You can have up to 500 bookmark folders.");
            }
            let id = self
                .paths
                .values()
                .max()
                .copied()
                .unwrap_or(UNFILED)
                .checked_add(1)
                .ok_or("Could not create this folder.")?;
            self.paths.insert(path, id);
            id
        };
        if !self.valid_paths() {
            return Err(
                "The folder path is too long. Choose a shorter name or a different parent.",
            );
        }
        Ok(id)
    }

    fn delete(&mut self, id: usize) -> usize {
        let parent = self.parent(id);
        let branch = self.branch(id);
        self.paths.retain(|_, n| !branch.contains(n));
        self.assigned.retain(|_, n| {
            if branch.contains(n) {
                *n = parent;
            }
            *n != ALL
        });
        parent
    }
}

#[derive(Default)]
pub struct Browser {
    pub view: usize,
    pub query: String,
    dialog: Option<Dialog>,
}

enum Dialog {
    Choose(Listing),
    Edit {
        current: Option<usize>,
        parent: usize,
        name: String,
        style: FolderStyle,
        row: Option<Listing>,
        error: Option<&'static str>,
        focus: bool,
    },
    Delete(usize),
}

impl FolderStyle {
    fn ink(self, ui: &Ui) -> Color32 {
        match self.color {
            Some([r, g, b]) => Color32::from_rgb(r, g, b),
            None => crate::colors(ui).accent,
        }
    }

    fn draw(self, ui: &Ui, at: Pos2) {
        let p = ui.painter();
        let ink = self.ink(ui);
        let stroke = egui::Stroke::new(1.4_f32, ink);
        match self.icon {
            FolderIcon::Folder => {
                let points = [
                    (-7., -5.),
                    (-2., -5.),
                    (0., -3.),
                    (7., -3.),
                    (7., 5.),
                    (-7., 5.),
                ];
                p.add(egui::Shape::closed_line(
                    points.map(|(x, y)| at + vec2(x, y)).to_vec(),
                    stroke,
                ));
            }
            FolderIcon::Star => {
                let points = (0..10)
                    .map(|i| {
                        let angle = (i as f32 / 5. - 0.5) * std::f32::consts::PI;
                        let radius = if i % 2 == 0 { 7.5 } else { 3.8 };
                        at + egui::Vec2::angled(angle) * radius
                    })
                    .collect();
                p.add(egui::Shape::closed_line(points, stroke));
            }
            FolderIcon::Skins => Kind::Skin.icon(p, at, ink),
            FolderIcon::Sounds => Kind::Sound.icon(p, at, ink),
            FolderIcon::Portraits => Kind::Portrait.icon(p, at, ink),
            FolderIcon::Effects => Kind::Effect.icon(p, at, ink),
            FolderIcon::Hud => Kind::Hud.icon(p, at, ink),
        }
    }

    fn picker(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            field_label(ui, "Icon");
            for (icon, label) in [
                (FolderIcon::Folder, "Folder"),
                (FolderIcon::Star, "Star"),
                (FolderIcon::Skins, "Skins"),
                (FolderIcon::Sounds, "Sounds"),
                (FolderIcon::Portraits, "Portraits"),
                (FolderIcon::Effects, "Effects"),
                (FolderIcon::Hud, "HUD"),
            ] {
                let button = choice(ui, self.icon == icon, label);
                Self { icon, ..*self }.draw(ui, button.rect.center());
                if button.clicked() {
                    self.icon = icon;
                }
            }
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 6.;
            ui.spacing_mut().button_padding = vec2(8., 5.);
            ui.spacing_mut().interact_size.y = 32.;
            field_label(ui, "Color");
            let accent = crate::colors(ui).accent;
            if ui
                .add(Button::selectable(
                    self.color.is_none(),
                    egui::RichText::new("Default").color(accent),
                ))
                .on_hover_text("Use the current theme color.")
                .clicked()
            {
                self.color = None;
            }
            for (label, rgb) in [
                ("Blue", [68, 157, 229]),
                ("Green", [73, 183, 133]),
                ("Purple", [166, 122, 234]),
                ("Pink", [235, 119, 170]),
                ("Orange", [232, 141, 68]),
                ("Red", [223, 92, 89]),
            ] {
                let button = choice(ui, self.color == Some(rgb), label);
                let [r, g, b] = rgb;
                ui.painter()
                    .circle_filled(button.rect.center(), 7., Color32::from_rgb(r, g, b));
                if button.clicked() {
                    self.color = Some(rgb);
                }
            }
            ui.menu_button("Custom", |ui| {
                ui.spacing_mut().slider_width = 190.;
                let mut color = self.ink(ui);
                if egui::color_picker::color_picker_color32(
                    ui,
                    &mut color,
                    egui::color_picker::Alpha::Opaque,
                ) {
                    self.color = Some([color.r(), color.g(), color.b()]);
                }
            });
        });
    }
}

fn field_label(ui: &mut Ui, label: &str) {
    let width = 92. - ui.spacing().item_spacing.x;
    ui.allocate_ui_with_layout(
        vec2(width, 32.),
        Layout::left_to_right(Align::Center),
        |ui| {
            ui.set_width(width);
            ui.label(label);
        },
    );
}

fn choice(ui: &mut Ui, selected: bool, label: &str) -> egui::Response {
    let button = ui.add_sized([32., 32.], Button::selectable(selected, ""));
    button.widget_info(|| {
        egui::WidgetInfo::selected(egui::WidgetType::SelectableLabel, true, selected, label)
    });
    button.on_hover_text(label)
}

// Show the same folder hierarchy in the filter, move picker and parent picker.
fn options(
    ui: &mut Ui,
    library: &Library,
    selected: Option<usize>,
    exclude: &BTreeSet<usize>,
) -> Option<usize> {
    let mut picked = None;
    ui.spacing_mut().item_spacing.y = 3.;
    let mut paths: Vec<_> = library.bookmark_folders.paths.iter().collect();
    paths.sort_unstable_by(|a, b| a.0.split('/').cmp(b.0.split('/')));
    for (path, &id) in paths {
        if exclude.contains(&id) {
            continue;
        }
        let depth = path.matches('/').count();
        let name = path.rsplit('/').next().unwrap();
        let icon = egui::Atom::custom(ui.id(), vec2(16. + 16. * depth.min(6) as f32, 16.));
        let button = Button::selectable(selected == Some(id), (icon, name))
            .truncate()
            .min_size(vec2(ui.available_width(), 30.))
            .atom_ui(ui);
        if let Some(rect) = button.rect(ui.id()) {
            library
                .folder_style(id)
                .draw(ui, rect.right_center() - vec2(8., 0.));
        }
        if button
            .response
            .on_hover_text(path.replace('/', " / "))
            .clicked()
        {
            picked = Some(id);
        }
    }
    picked
}

impl Browser {
    pub fn choose(&mut self, row: Listing) {
        self.dialog = Some(Dialog::Choose(row));
    }

    fn editor(
        &mut self,
        library: &Library,
        current: Option<usize>,
        parent: usize,
        row: Option<Listing>,
    ) {
        let name = current
            .and_then(|n| library.bookmark_folders.path(n))
            .unwrap_or("")
            .rsplit('/')
            .next()
            .unwrap()
            .into();
        self.dialog = Some(Dialog::Edit {
            current,
            parent,
            name,
            style: current
                .map(|id| library.folder_style(id))
                .unwrap_or_default(),
            row,
            error: None,
            focus: true,
        });
    }

    pub fn toolbar_width(&self) -> f32 {
        if self.view > UNFILED { 424. } else { 324. }
    }

    pub fn back_link(&mut self, ui: &mut Ui, folders: &BookmarkFolders) {
        if self.view > UNFILED && folders.path(self.view).is_none() {
            self.view = ALL;
        }
        if self.view != ALL {
            let parent = folders.parent(self.view);
            let name = folders
                .path(parent)
                .and_then(|s| s.rsplit('/').next())
                .unwrap_or("Bookmarks");
            if crate::navigation::back_link(ui, &format!("Back to {name}")) {
                self.view = parent;
            }
        }
    }

    pub fn toolbar(&mut self, ui: &mut Ui, library: &Library, busy: bool) {
        let folders = &library.bookmark_folders;
        ui.spacing_mut().interact_size.y = 34.;
        let label = folders.label(self.view);
        let inside = self.view > UNFILED;
        let buttons = if inside { 218. } else { 118. };
        egui::ComboBox::from_id_salt("bookmark filter")
            .selected_text(&label)
            .width((ui.available_width() - buttons).clamp(150., 206.))
            .truncate()
            .height((ui.ctx().content_rect().height() * 0.5).min(400.))
            .show_ui(ui, |ui| {
                ui.set_width(244.);
                ui.with_layout(Layout::top_down_justified(Align::Min), |ui| {
                    ui.selectable_value(&mut self.view, ALL, "All bookmarks");
                    ui.selectable_value(&mut self.view, UNFILED, "Unfiled");
                    if !folders.paths.is_empty() {
                        ui.separator();
                        if let Some(id) = options(ui, library, Some(self.view), &BTreeSet::new()) {
                            self.view = id;
                        }
                    }
                });
            })
            .response
            .on_hover_text(label);
        if ui
            .add_enabled(
                !busy,
                Button::new(if inside {
                    "New subfolder"
                } else {
                    "New folder"
                })
                .min_size(vec2(110., 34.)),
            )
            .clicked()
        {
            self.editor(library, None, if inside { self.view } else { ALL }, None);
        }
        if inside
            && ui
                .add_enabled(!busy, Button::new("Edit folder").min_size(vec2(92., 34.)))
                .clicked()
        {
            self.editor(library, Some(self.view), folders.parent(self.view), None);
        }
    }

    pub fn cards(&mut self, ui: &mut Ui, library: &Library, grid: bool, busy: bool) -> bool {
        let folders = &library.bookmark_folders;
        if self.view == UNFILED || folders.paths.is_empty() {
            return false;
        }
        let prefix = folders
            .path(self.view)
            .map(|p| format!("{p}/"))
            .unwrap_or_default();
        let query = self.query.trim().to_lowercase();
        let children: Vec<_> = folders
            .paths
            .iter()
            .filter_map(|(path, &id)| {
                let name = path.strip_prefix(&prefix)?;
                let visible = if query.is_empty() {
                    !name.contains('/')
                } else {
                    name.to_lowercase().contains(&query)
                };
                visible.then_some((id, name))
            })
            .collect();
        if children.is_empty() {
            return false;
        }
        ui.scope(|ui| {
            let palette = crate::colors(ui);
            ui.visuals_mut().widgets.inactive.weak_bg_fill = palette.panel;
            ui.spacing_mut().button_padding.x = 12.;
            crate::online_view::cards(ui, grid, &children, |ui, &(id, name), _| {
                let icon = egui::Atom::custom(ui.id(), vec2(38., 30.));
                let next = egui::Atom::custom(ui.id().with("arrow"), vec2(16., 16.));
                let label = egui::RichText::new(name.replace('/', " / ")).size(15.);
                let button = Button::new((icon, label))
                    .right_text(next)
                    .corner_radius(5)
                    .min_size(vec2(ui.available_width(), 48.))
                    .truncate()
                    .atom_ui(ui);
                if let Some(rect) = button.rect(ui.id()) {
                    let at = rect.left_center() + vec2(15., 0.);
                    let style = library.folder_style(id);
                    let badge = egui::Rect::from_center_size(at, vec2(30., 30.));
                    ui.painter()
                        .rect_filled(badge, 5, style.ink(ui).gamma_multiply(0.12));
                    style.draw(ui, at);
                    let at = button.response.rect.right_center() - vec2(23., 0.);
                    ui.painter().add(egui::Shape::line(
                        vec![at + vec2(-2., -4.), at + vec2(2., 0.), at + vec2(-2., 4.)],
                        egui::Stroke::new(1.3_f32, palette.muted),
                    ));
                }
                let button = button
                    .response
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .on_hover_ui(|ui| {
                        ui.label(folders.label(id));
                    });
                button.context_menu(|ui| {
                    use crate::mod_menu::{menu_style, row};
                    menu_style(ui, busy);
                    for (label, current, parent) in [
                        ("New subfolder", None, id),
                        ("Edit folder", Some(id), folders.parent(id)),
                    ] {
                        if ui.add(row(label)).clicked() {
                            self.editor(library, current, parent, None);
                            ui.close();
                        }
                    }
                    ui.separator();
                    if ui.add(row("Delete folder")).clicked() {
                        self.dialog = Some(Dialog::Delete(id));
                        ui.close();
                    }
                });
                if button.clicked() {
                    self.view = id;
                    self.query.clear();
                }
            });
        });
        true
    }

    pub fn dialog(
        &mut self,
        ctx: &egui::Context,
        library: &Library,
        busy: bool,
    ) -> Option<Library> {
        let mut dialog = self.dialog.take()?;
        let folders = &library.bookmark_folders;
        let mut updated = None;
        let modal = crate::profile_modal(ctx, "bookmark folders").show(ctx, |ui| {
            crate::profile_modal_size(ui);
            match &mut dialog {
                Dialog::Choose(row) => {
                    let height = (ctx.content_rect().height() - 230.).clamp(70., 420.);
                    ui.set_max_height(height + 150.);
                    let saved = library
                        .bookmarks
                        .iter()
                        .find(|b| b.origin.matches(&row.origin));
                    let selected = saved.map(|b| folders.location(b));
                    ui.heading(if saved.is_some() {
                        "Move to folder"
                    } else {
                        "Bookmark in folder"
                    });
                    ui.add(egui::Label::new(&row.name).truncate())
                        .on_hover_text(&row.name);
                    let chosen = egui::ScrollArea::vertical()
                        .max_height(height)
                        .show(ui, |ui| {
                            ui.spacing_mut().item_spacing.y = 3.;
                            if busy {
                                ui.disable();
                            }
                            if ui
                                .add(
                                    Button::selectable(selected == Some(UNFILED), "Unfiled")
                                        .min_size(vec2(ui.available_width(), 30.)),
                                )
                                .clicked()
                            {
                                return Some(UNFILED);
                            }
                            options(ui, library, selected, &BTreeSet::new())
                        })
                        .inner;
                    if let Some(id) = chosen {
                        if Some(id) != selected {
                            let mut next = library.clone();
                            next.file_bookmark(row, id);
                            updated = Some(next);
                        }
                        ui.close();
                    }
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!busy, crate::primary(ui, "New folder"))
                            .clicked()
                        {
                            let parent = selected.filter(|n| *n > UNFILED).unwrap_or(ALL);
                            self.editor(library, None, parent, Some(row.clone()));
                        }
                        if ui.button("Cancel").clicked() {
                            ui.close();
                        }
                    });
                }
                Dialog::Edit {
                    current,
                    parent,
                    name,
                    style,
                    row,
                    error,
                    focus,
                } => {
                    ui.heading(if current.is_some() {
                        "Edit folder"
                    } else {
                        "New folder"
                    });
                    let field = crate::text_field(
                        ui,
                        [ui.available_width(), 34.],
                        egui::TextEdit::singleline(name)
                            .hint_text("Folder name")
                            .margin(egui::Margin::symmetric(10, 3))
                            .char_limit(64)
                            .vertical_align(Align::Center),
                    );
                    if std::mem::take(focus) {
                        field.request_focus();
                    }
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    ui.spacing_mut().interact_size.y = 32.;
                    ui.horizontal(|ui| {
                        field_label(ui, "Parent folder");
                        egui::ComboBox::from_id_salt("parent folder")
                            .width(ui.available_width())
                            .selected_text(if *parent == ALL {
                                "Bookmarks".into()
                            } else {
                                folders.label(*parent)
                            })
                            .truncate()
                            .height((ctx.content_rect().height() * 0.4).min(360.))
                            .show_ui(ui, |ui| {
                                ui.selectable_value(parent, ALL, "Bookmarks");
                                let exclude =
                                    current.map(|id| folders.branch(id)).unwrap_or_default();
                                if let Some(id) = options(ui, library, Some(*parent), &exclude) {
                                    *parent = id;
                                }
                            });
                    });
                    style.picker(ui);
                    if let Some(error) = error {
                        ui.colored_label(crate::colors(ui).error, *error);
                    }
                    ui.horizontal(|ui| {
                        let enabled = !busy && !name.trim().is_empty();
                        let label = if current.is_some() {
                            "Save"
                        } else if row.is_some() {
                            "Create and add"
                        } else {
                            "Create"
                        };
                        if ui.add_enabled(enabled, crate::primary(ui, label)).clicked()
                            || (enter && enabled)
                        {
                            let mut next = library.clone();
                            match next.bookmark_folders.edit(*current, *parent, name) {
                                Ok(id) => {
                                    if *style == FolderStyle::default() {
                                        next.folder_styles.remove(&id.to_string());
                                    } else {
                                        next.folder_styles.insert(id.to_string(), *style);
                                    }
                                    if let Some(row) = row {
                                        next.file_bookmark(row, id);
                                    } else if current.is_none() || self.view != id {
                                        self.view = *parent;
                                        self.query.clear();
                                    }
                                    if next.bookmark_folders.paths != folders.paths
                                        || next.folder_styles != library.folder_styles
                                        || row.is_some()
                                    {
                                        updated = Some(next);
                                    }
                                    ui.close();
                                }
                                Err(e) => *error = Some(e),
                            }
                        }
                        if ui.button("Cancel").clicked() {
                            ui.close();
                        }
                        if let Some(id) = *current {
                            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                if ui
                                    .add_enabled(!busy, Button::new("Delete folder"))
                                    .clicked()
                                {
                                    self.dialog = Some(Dialog::Delete(id));
                                }
                            });
                        }
                    });
                }
                Dialog::Delete(id) => {
                    let parent = folders.parent(*id);
                    ui.heading("Delete folder");
                    ui.label(format!(
                        "Delete {} and its subfolders? The bookmarks will move to {}.",
                        folders.label(*id),
                        folders.label(if parent == ALL { UNFILED } else { parent })
                    ));
                    ui.horizontal(|ui| {
                        if ui
                            .add_enabled(!busy, crate::primary(ui, "Delete folder"))
                            .clicked()
                        {
                            let mut next = library.clone();
                            self.view = next.delete_folder(*id);
                            self.query.clear();
                            updated = Some(next);
                            ui.close();
                        }
                        if ui.button("Cancel").clicked() {
                            ui.close();
                        }
                    });
                }
            }
        });
        if !modal.should_close() && self.dialog.is_none() {
            self.dialog = Some(dialog);
        }
        updated
    }
}
