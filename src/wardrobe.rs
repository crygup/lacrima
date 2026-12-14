use crate::{
    App, colors,
    deadlock::{self, Mod},
    online, online_view, settings, vpk,
};
use eframe::egui::{
    self, Align2, Color32, Context, FontId, Rect, RichText, Sense, TextureHandle, Ui, pos2, vec2,
};
use std::{
    collections::{BTreeMap, HashMap},
    path::Path,
    sync::{Arc, LazyLock, OnceLock, mpsc},
};

#[derive(Default, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Tab {
    #[default]
    Heroes,
    World,
    Other,
}
struct Target {
    name: &'static str,
    tab: Tab,
    aliases: &'static str,
}
const ART_CELL: usize = 252;
const ART_COLUMNS: usize = 8;
static TARGETS: LazyLock<Vec<Target>> = LazyLock::new(|| {
    include_str!("../assets/wardrobe.txt")
        .lines()
        .map(|line| {
            let mut parts = line.split('|');
            let tab = if parts.next() == Some("hero") {
                Tab::Heroes
            } else {
                Tab::World
            };
            Target {
                tab,
                name: parts.next().unwrap(),
                aliases: parts.next().unwrap(),
            }
        })
        .collect()
});

pub(crate) fn hero_aliases() -> impl Iterator<Item=(&'static str, &'static str)> {
    TARGETS.iter().filter(|t| t.tab == Tab::Heroes)
        .flat_map(|t| t.aliases.split(',').map(move |alias| (alias, t.name)))
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
pub(super) enum Kind {
    Skin,
    Sound,
    Portrait,
    Effect,
    Hud,
    Other,
}
impl Kind {
    pub(super) fn icon(self, p: &egui::Painter, c: egui::Pos2, ink: Color32) {
        let s = egui::Stroke::new(1.25_f32, ink);
        let path = |points: &[(f32, f32)]| {
            p.add(egui::Shape::line(
                points.iter().map(|&(x, y)| c + vec2(x, y)).collect(),
                s,
            ));
        };
        match self {
            Self::Skin => crate::paint_shirt(p, c, s),
            Self::Sound => {
                path(&[(-3., 4.), (-3., -4.), (6., -6.), (6., 2.)]);
                for v in [vec2(-5., 4.), vec2(4., 2.)] {
                    p.circle_filled(c + v, 2.3, ink);
                }
            }
            Self::Portrait => {
                p.rect_stroke(
                    Rect::from_center_size(c, vec2(14., 13.)),
                    2,
                    s,
                    egui::StrokeKind::Inside,
                );
                p.circle_filled(c + vec2(3., -2.), 1.2, ink);
                path(&[(-6., 3.), (-2., -1.), (5., 6.)]);
            }
            Self::Effect => path(&[
                (0., -7.),
                (2., -2.),
                (6., 0.),
                (2., 2.),
                (0., 7.),
                (-2., 2.),
                (-6., 0.),
                (-2., -2.),
                (0., -7.),
            ]),
            Self::Hud => {
                p.circle_stroke(c, 5., s);
                for n in 0..4 {
                    let v = egui::Vec2::angled(n as f32 * std::f32::consts::FRAC_PI_2);
                    p.line_segment([c + 3. * v, c + 7. * v], s);
                }
            }
            Self::Other => {
                for x in [-5., 0., 5.] {
                    p.circle_filled(c + vec2(x, 0.), 1.5, ink);
                }
            }
        }
    }
    fn label(self) -> &'static str {
        match self {
            Self::Skin => "Skins",
            Self::Sound => "Sounds",
            Self::Portrait => "Portraits",
            Self::Effect => "Effects",
            Self::Hud => "HUD",
            Self::Other => "Other",
        }
    }
    fn path(path: &str) -> Self {
        if path.starts_with("models/") || path.starts_with("materials/models/") {
            Self::Skin
        } else if path.starts_with("sounds/") || path.starts_with("soundevents/") {
            Self::Sound
        } else if path.starts_with("panorama/images/heroes/") {
            Self::Portrait
        } else if path.starts_with("particles/") || path.starts_with("materials/particle/") {
            Self::Effect
        } else if path.starts_with("panorama/") {
            Self::Hud
        } else if path.starts_with("materials/") {
            Self::Skin
        } else {
            Self::Other
        }
    }
}
fn tokens(s: &str) -> String {
    s.to_ascii_lowercase()
        .split(|c: char| !c.is_ascii_alphanumeric())
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join("_")
}
static ALIASES: LazyLock<HashMap<String, usize>> = LazyLock::new(|| {
    TARGETS
        .iter()
        .enumerate()
        .flat_map(|(i, t)| t.aliases.split(',').map(move |s| (tokens(s), i)))
        .collect()
});

// Match the first target in a resource path. A skin named "silver" under
// heroes/ivy still belongs to Ivy. One package may replace several heroes.
fn path_target(path: &str) -> Option<usize> {
    let mut rest = path;
    while !rest.is_empty() {
        let mut ends = rest
            .match_indices('_')
            .map(|(i, _)| i)
            .chain(std::iter::once(rest.len()));
        let first = ends.next()?;
        for n in [ends.next(), ends.next(), Some(first)]
            .into_iter()
            .flatten()
        {
            if let Some(i) = ALIASES.get(&rest[..n]) {
                return Some(*i);
            }
        }
        rest = rest.get(first + 1..)?;
    }
    None
}
#[derive(Default)]
struct Group {
    targets: BTreeMap<usize, Kind>,
    skin_conflicts: BTreeMap<usize, Vec<usize>>,
    error: Option<String>,
}
fn classify<'a>(name: &str, paths: impl Iterator<Item = &'a str>) -> Group {
    let mut group = Group::default();
    let mut generic = Kind::Other;
    let mut icons = 0;
    let mut first_portrait = None;
    let mut multiple = false;
    for path in paths {
        let kind = Kind::path(path);
        generic = generic.min(kind);
        if let Some(image) = path.strip_prefix("panorama/images/")
            && (image.starts_with("ranked/badges/") || matches!(
                image.split('/').next(),
                Some("icons" | "items" | "upgrades" | "abilities" | "control_icons" | "minimap" | "hero_badges")
            ))
            && (!image.starts_with("minimap/")
                || image.contains("marker")
                || image.contains("icon"))
            && (image.ends_with(".vtex_c") || image.ends_with(".vsvg_c"))
        {
            icons += 1;
        }
        if path.ends_with(".cur")
            || path.ends_with(".ani")
            || path.strip_prefix("resource/cursors/").is_some_and(crate::online::cursor_image)
            || path.starts_with("panorama/images/cursors/")
        {
            group.targets.insert(ALIASES["cursor"], Kind::Hud);
        }
        // Ignore mod-private images and audio. A menu can ship its own icons
        // for every hero without replacing any of the game's portraits.
        if kind == Kind::Other
            || (kind == Kind::Hud
                && !matches!(
                    path.strip_prefix("panorama/images/")
                        .and_then(|s| s.split('/').next()),
                    Some("npcs" | "minimap" | "abilities" | "hud" | "hero_names")
                ))
            || (path.starts_with("sounds/")
                && !matches!(
                    path.split('/').nth(1),
                    Some(
                        "abilities"
                            | "weapons"
                            | "player"
                            | "vo"
                            | "npc"
                            | "gameplay"
                            | "world"
                            | "ui"
                            | "music"
                            | "cosmetics"
                    )
                ))
        {
            continue;
        }
        if let Some(i) = path_target(&tokens(path)) {
            if kind == Kind::Portrait && TARGETS[i].tab == Tab::Heroes {
                multiple |= *first_portrait.get_or_insert(i) != i;
            }
            group
                .targets
                .entry(i)
                .and_modify(|old| *old = (*old).min(kind))
                .or_insert(kind);
        }
    }
    let title = format!("_{}_", tokens(name));
    let needs_name = group.targets.is_empty();
    for (i, t) in TARGETS.iter().enumerate() {
        let named = title.contains(&format!("_{}_", tokens(t.name)))
            || (t.tab == Tab::World
                && t.aliases
                    .split(',')
                    .any(|a| title.contains(&format!("_{a}_"))));
        if named && (needs_name || t.tab == Tab::World) {
            group.targets.entry(i).or_insert(generic);
        }
    }
    if multiple || icons >= 2 || group.targets.contains_key(&ALIASES["icon_pack"]) {
        group.targets.insert(ALIASES["icon_pack"], Kind::Portrait);
    }
    group
}

fn index(root: &Path, items: &[Mod]) -> Vec<Group> {
    let mut groups: Vec<Group> = Vec::with_capacity(items.len());
    let mut owners = HashMap::<String, Vec<(usize, u32)>>::new();
    for (i, item) in items.iter().enumerate() {
        if !item.available() {
            groups.push(Group::default());
            continue;
        }
        let title = format!("{} {}", item.name, item.filename);
        let files = deadlock::mod_folder(root, item)
            .and_then(|dir| vpk::entries(&dir.join("pak_dir.vpk")));
        let files = match files {
            Ok(files) => files,
            Err(e) => {
                groups.push(Group { error: Some(e.to_string()), ..classify(&title, std::iter::empty()) });
                continue;
            }
        };
        let mut group = classify(&title, files.keys().map(String::as_str));
        // Track different replacements for the same hero asset. Compatible equipment
        // and identical shared resources can stay enabled together.
        for (path, crc) in files {
            if Kind::path(&path) != Kind::Skin { continue; }
            let Some(hero) = path_target(&tokens(&path)) else { continue };
            if TARGETS[hero].tab != Tab::Heroes { continue; }
            let versions = owners.entry(path).or_default();
            for &(other, previous) in versions.iter() {
                if previous == crc { continue; }
                let peers = group.skin_conflicts.entry(hero).or_default();
                if !peers.contains(&other) {
                    peers.push(other);
                    groups[other].skin_conflicts.entry(hero).or_default().push(i);
                }
            }
            versions.push((i, crc));
        }
        groups.push(group);
    }
    groups
}

struct WearUndo {
    profile: String,
    hero: usize,
    // Each flag was toggled. Undo only while every affected mod still has the expected value.
    flags: Vec<(String, bool)>,
}

impl WearUndo {
    fn wear(profile: &mut deadlock::Profile, hero: usize, selected: usize, peers: &[usize]) -> Self {
        let mut flags = Vec::new();
        for &i in std::iter::once(&selected).chain(peers) {
            let item = &mut profile.mods[i];
            let enable = i == selected;
            if item.enabled != enable {
                item.enabled = enable;
                flags.push((item.folder.clone(), enable));
            }
        }
        Self { profile: profile.name.clone(), hero, flags }
    }

    fn restore(&self, profile: &mut deadlock::Profile) {
        for item in &mut profile.mods {
            if let Some((_, expected)) = self.flags.iter().find(|(id, _)| *id == item.folder) {
                item.enabled = !*expected;
            }
        }
    }

    fn matches(&self, profile: &deadlock::Profile) -> bool {
        self.profile == profile.name && self.flags.iter().all(|(id, expected)| {
            profile.mods.iter().any(|m| m.folder == *id && m.enabled == *expected)
        })
    }
}

#[derive(Default)]
pub struct Wardrobe {
    pub(super) tab: Tab,
    pub(super) selected: Option<usize>,
    pub(super) category: Option<Kind>,
    scene: Option<(usize, Arc<OnceLock<TextureHandle>>)>,
    pub(super) query: String,
    installed_only: bool,
    wear_undo: Option<WearUndo>,
    source: Option<Vec<String>>,
    groups: Vec<Group>,
    art: Option<TextureHandle>,
    cursor: OnceLock<TextureHandle>,
    pending: Option<mpsc::Receiver<(Vec<Group>, TextureHandle)>>,
}
impl Wardrobe {
    pub fn leave(&mut self) {
        self.source = None;
        self.scene = None;
    }
    fn ready(&mut self, ctx: &Context, root: &Path, items: &[Mod]) -> bool {
        if self
            .source
            .as_ref()
            .is_none_or(|ids| !ids.iter().eq(items.iter().map(|m| &m.folder)))
        {
            self.source = Some(items.iter().map(|m| m.folder.clone()).collect());
            let (send, recv) = mpsc::channel();
            self.pending = Some(recv);
            let (ctx, root, items, art) = (
                ctx.clone(),
                root.to_owned(),
                items.to_vec(),
                self.art.clone(),
            );
            std::thread::spawn(move || {
                let art = art.unwrap_or_else(|| {
                    ctx.load_texture(
                        "Wardrobe",
                        crate::online_images::decode(
                            include_bytes!("../assets/wardrobe.webp"),
                            2048,
                        )
                        .unwrap(),
                        egui::TextureOptions::LINEAR,
                    )
                });
                let _ = send.send((index(&root, &items), art));
                ctx.request_repaint();
            });
        }
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Ok((groups, art)) => {
                    self.groups = groups;
                    self.art = Some(art);
                    self.pending = None;
                }
                Err(mpsc::TryRecvError::Empty) => return false,
                Err(_) => {
                    self.source = None;
                    return false;
                }
            }
        }
        true
    }
    fn portrait(&self, ui: &Ui, i: usize, area: Rect) {
        let edge = area.width().min(area.height());
        if TARGETS[i].name == "Icon Packs" {
            for (key, x, y) in [
                ("abrams", -1., -1.),
                ("hornet", 1., -1.),
                ("ivy", -1., 1.),
                ("wraith", 1., 1.),
            ] {
                self.portrait(
                    ui,
                    ALIASES[key],
                    Rect::from_center_size(
                        area.center() + vec2(x, y) * (edge * 0.21),
                        egui::Vec2::splat(edge * 0.39),
                    ),
                );
            }
            return;
        }
        if TARGETS[i].name == "Cursors" {
            let cursor = self.cursor.get_or_init(|| ui.ctx().load_texture(
                "Deadlock cursor",
                crate::online_images::decode(include_bytes!("../assets/cursor.png"), 64).unwrap(),
                egui::TextureOptions::LINEAR,
            ));
            let size = cursor.size_vec2();
            ui.painter().image(
                cursor.id(),
                Rect::from_center_size(area.center(), size * ((edge * 0.70).min(104.) / size.y)),
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
            return;
        }
        let Some(art) = &self.art else { return };
        let size = egui::Vec2::splat((ART_CELL - 4) as f32);
        let start = vec2(
            (i % ART_COLUMNS * ART_CELL + 2) as f32,
            (i / ART_COLUMNS * ART_CELL + 2) as f32,
        );
        let uv = Rect::from_min_size((start / art.size_vec2()).to_pos2(), size / art.size_vec2());
        let scale = (area.width() / size.x).min(area.height() / size.y);
        ui.painter().image(
            art.id(),
            Rect::from_center_size(area.center(), size * scale),
            uv,
            Color32::WHITE,
        );
    }
    fn gallery(&mut self, ui: &mut Ui, items: &[Mod]) {
        ui.horizontal(|ui| {
            let hint = if self.tab == Tab::Heroes {
                "Search heroes"
            } else {
                "Search world objects"
            };
            let width = (ui.available_width() - 156. - ui.spacing().item_spacing.x).max(80.);
            crate::online_view::catalog_search(ui, width, &mut self.query, hint);
            let (_, row) = ui.allocate_space(vec2(156., 34.));
            let p = colors(ui);
            ui.painter().rect_filled(
                row,
                5,
                if ui.rect_contains_pointer(row) {
                    p.hover
                } else {
                    p.panel
                },
            );
            ui.painter().text(
                row.left_center() + vec2(12., 0.),
                Align2::LEFT_CENTER,
                "Installed only",
                FontId::proportional(14.),
                p.text,
            );
            if settings::toggle(
                ui,
                row.shrink2(vec2(5., 0.)),
                "Installed only",
                self.installed_only,
                vec2(36., 20.),
            )
            .clicked()
            {
                self.installed_only = !self.installed_only;
            }
        });
        let q = self.query.trim().to_ascii_lowercase();
        let mut counts = vec![(0, 0); TARGETS.len()];
        for (g, m) in self.groups.iter().zip(items) {
            for &i in g.targets.keys() {
                counts[i].0 += usize::from(m.enabled);
                counts[i].1 += 1;
            }
        }
        let ids: Vec<_> = TARGETS
            .iter()
            .enumerate()
            .filter(|(i, t)| {
                t.tab == self.tab
                    && (!self.installed_only || counts[*i].1 != 0)
                    && (q.is_empty() || t.name.to_ascii_lowercase().contains(&q))
            })
            .map(|(i, _)| i)
            .collect();
        if ids.is_empty() {
            ui.weak("No matches. Try another search or turn off Installed only.");
        }
        crate::scroll::show(egui::ScrollArea::vertical()
            .id_salt(("wardrobe", self.tab))
            .auto_shrink([false, false]), ui, |ui| {
                let gap = ui.spacing().item_spacing.x;
                let cols = ((ui.available_width() + gap) / (146. + gap))
                    .floor()
                    .max(1.) as usize;
                let w = (ui.available_width() + gap) / cols as f32 - gap;
                for row in ids.chunks(cols) {
                    ui.horizontal(|ui| {
                        for &i in row {
                            let t = &TARGETS[i];
                            let (enabled, count) = counts[i];
                            let size = if t.tab == Tab::World { 120. } else { w - 10. };
                            let (rect, r) =
                                ui.allocate_exact_size(vec2(w, size + 56.), Sense::click());
                            r.widget_info(|| {
                                egui::WidgetInfo::labeled(egui::WidgetType::Button, true, t.name)
                            });
                            let r = r.on_hover_cursor(egui::CursorIcon::PointingHand);
                            if r.clicked() {
                                self.selected = Some(i);
                                self.category = None;
                            }
                            if !ui.is_rect_visible(rect) {
                                continue;
                            }
                            let p = colors(ui);
                            let painter = ui.painter();
                            painter.rect_filled(
                                rect,
                                6,
                                if r.hovered() { p.hover } else { p.panel },
                            );
                            self.portrait(
                                ui,
                                i,
                                Rect::from_center_size(
                                    pos2(rect.center().x, rect.top() + 5. + size / 2.),
                                    vec2(w, size),
                                ),
                            );
                            painter.text(
                                rect.center_bottom() - vec2(0., 34.),
                                Align2::CENTER_CENTER,
                                t.name,
                                FontId::proportional(16.),
                                p.text,
                            );
                            let status = if count == 0 {
                                "No mods".into()
                            } else {
                                format!("{enabled} of {count} enabled")
                            };
                            painter.text(
                                rect.center_bottom() - vec2(0., 15.),
                                Align2::CENTER_CENTER,
                                status,
                                FontId::proportional(13.),
                                if enabled > 0 { p.accent } else { p.muted },
                            );
                        }
                    });
                }
            });
    }
}

fn hero_image(i: usize) -> Option<egui::ColorImage> {
    use std::io::{Cursor, Read};
    let bytes = include_bytes!("../assets/wardrobe-scenes.zip");
    let mut archive = zip::ZipArchive::new(Cursor::new(&bytes[..])).ok()?;
    let mut file = archive.by_name(&format!("{}.webp", TARGETS[i].name)).ok()?;
    let mut data = Vec::with_capacity(file.size() as usize);
    file.read_to_end(&mut data).ok()?;
    crate::online_images::decode(&data, 1170)
}

fn world_query(name: &str) -> &str {
    match name {
        "Sinner's Sacrifice" => "sinner",
        "Soul Urn" => "urn",
        "Icon Packs" => "icon",
        "Neutral Camps" => "neutral",
        "Midboss" => "Midboss",
        n => n.strip_suffix('s').unwrap_or(n),
    }
}

impl Wardrobe {
    fn world_picker(&mut self, ui: &mut Ui) -> Rect {
        let targets = || {
            TARGETS
                .iter()
                .enumerate()
                .filter(|(_, t)| t.tab == Tab::World)
        };
        let mut current = self.selected.unwrap();
        let mut area = ui.available_rect_before_wrap();
        if area.width() < 730. {
            crate::dropdown::Dropdown::from_id_salt("world picker")
                .width(210.)
                .selected_text(TARGETS[current].name)
                .show_ui(ui, |ui| {
                    for (i, t) in targets() {
                        ui.selectable_value(&mut current, i, t.name);
                    }
                });
            area = ui.available_rect_before_wrap();
        } else {
            let mut rail = area;
            rail.set_width(228.);
            area.set_left(rail.right() + 24.);
            let mut menu = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt("world picker")
                    .max_rect(rail),
            );
            let p = colors(ui);
            let mut counts = vec![0; TARGETS.len()];
            for g in &self.groups {
                for &i in g.targets.keys() {
                    counts[i] += 1;
                }
            }
            crate::scroll::show(egui::ScrollArea::vertical()
                .id_salt("world choices"), &mut menu, |ui| {
                    ui.spacing_mut().item_spacing.y = 4.;
                    for (i, t) in targets() {
                        let (row, r) =
                            ui.allocate_exact_size(vec2(ui.available_width(), 41.), Sense::click());
                        r.widget_info(|| {
                            egui::WidgetInfo::selected(
                                egui::WidgetType::SelectableLabel,
                                true,
                                i == current,
                                t.name,
                            )
                        });
                        if ui.is_rect_visible(row) {
                            if i == current || r.hovered() || r.has_focus() {
                                ui.painter().rect_filled(
                                    row,
                                    5,
                                    if r.hovered() { p.hover } else { p.selected },
                                );
                            }
                            self.portrait(
                                ui,
                                i,
                                Rect::from_center_size(
                                    row.left_center() + vec2(23., 0.),
                                    vec2(32., 32.),
                                ),
                            );
                            let ink = if i == current { p.accent } else { p.text };
                            ui.painter().text(
                                row.left_center() + vec2(47., 0.),
                                Align2::LEFT_CENTER,
                                t.name,
                                FontId::proportional(15.),
                                ink,
                            );
                            ui.painter().text(
                                row.right_center() - vec2(15., 0.),
                                Align2::RIGHT_CENTER,
                                counts[i].to_string(),
                                FontId::proportional(14.),
                                p.muted,
                            );
                        }
                        if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                            current = i;
                        }
                    }
                });
        }
        self.selected = Some(current);
        area.set_width(area.width().min(1060.));
        area
    }

    fn world_heading(&self, ui: &mut Ui, i: usize, total: usize, enabled: usize) -> bool {
        let compact = ui.available_height() < 420.;
        let size = if compact { 94. } else { 150. };
        let p = colors(ui);
        let (row, _) =
            ui.allocate_exact_size(vec2(ui.available_width(), size + 20.), Sense::hover());
        ui.painter().rect_filled(row, 7, p.panel);
        self.portrait(
            ui,
            i,
            Rect::from_center_size(
                row.left_center() + vec2(14. + size / 2., 0.),
                vec2(size, size),
            ),
        );
        let left = row.left() + size + 30.;
        let large = row.right() - left > 300. && !compact;
        let mut info = ui.new_child(egui::UiBuilder::new().id_salt("world heading").max_rect(
            Rect::from_min_max(
                pos2(left, row.center().y - if large { 51. } else { 46. }),
                row.right_bottom() - vec2(12., 0.),
            ),
        ));
        info.spacing_mut().item_spacing.y = 6.;
        info.label(crate::title(TARGETS[i].name, if large { 29. } else { 22. }));
        info.colored_label(
            p.muted,
            if total == 0 {
                "No mods installed".to_owned()
            } else {
                format!("{enabled} of {total} enabled")
            },
        );
        info.add_sized([142., 30.], egui::Button::new("Browse online mods"))
            .clicked()
    }

    fn backdrop(&mut self, ui: &Ui, i: usize, area: Rect) {
        if self.scene.as_ref().is_none_or(|s| s.0 != i) {
            let slot = Arc::new(OnceLock::new());
            self.scene = Some((i, slot.clone()));
            let ctx = ui.ctx().clone();
            std::thread::spawn(move || {
                if let Some(image) = hero_image(i) {
                    let _ = slot.set(ctx.load_texture(
                        "Hero scene",
                        image,
                        egui::TextureOptions::LINEAR,
                    ));
                    ctx.request_repaint();
                }
            });
        }
        if let Some(art) = self.scene.as_ref().and_then(|s| s.1.get()) {
            let px = art.size_vec2();
            let size = px * (area.width() / px.x).min(area.height() / px.y);
            let rect = Rect::from_min_size(area.right_top() - vec2(size.x, 0.), size);
            ui.painter().image(
                art.id(),
                rect,
                Rect::from_min_max(pos2(0., 0.), pos2(1., 1.)),
                Color32::WHITE,
            );
        }
    }

    // Reserve space for the face on wide screens. On narrower screens
    // move the cards below the portrait and the category picker.
    fn hero_layout(
        &mut self,
        ui: &mut Ui,
        i: usize,
        groups: &BTreeMap<Kind, Vec<usize>>,
        items: &[Mod],
    ) -> (Rect, bool) {
        let area = ui.available_rect_before_wrap();
        let wide = area.width() >= 820. && area.height() >= 400.;
        let rail = if wide {
            (area.width() * 0.21).clamp(210., 260.)
        } else {
            (area.width() * 0.60).min(290.)
        };
        let mut cards = area;
        let mut image = area;
        let mut menu = area;
        menu.set_width(rail);
        if wide {
            image.set_top((area.top() - 78.).max(ui.max_rect().top()));
            cards.set_left(menu.right() + 26.);
            let available = area.right() - cards.left();
            let card_width = if available >= 1030. {
                680.
            } else {
                (available * 0.49).clamp(275., 334.)
            };
            cards.set_width(card_width);
            image.set_left(cards.right() - ((area.right() - cards.right()) * 0.17));
        } else {
            let height = (area.height() - 322.).clamp(110., 190.);
            menu.set_height(height);
            image.set_left(menu.right());
            image.set_bottom(menu.bottom() + 6.);
            image.set_top((area.top() - 54.).max(ui.max_rect().top()));
            cards.set_top(menu.bottom() + 14.);
            cards.set_width(
                area.width()
                    .min(if area.width() >= 676. { 680. } else { 310. }),
            );
        }
        self.backdrop(ui, i, image);
        let mut menu = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("hero categories")
                .max_rect(menu),
        );
        let ui = &mut menu;
        let p = colors(ui);
        let name = TARGETS[i].name;
        let count = groups.values().map(Vec::len).sum::<usize>();
        let enabled = groups
            .values()
            .flatten()
            .filter(|&&n| items[n].enabled)
            .count();
        if self.category.is_none_or(|k| !groups.contains_key(&k)) {
            self.category = groups.keys().next().copied();
        }
        ui.label(crate::title(
            name,
            if name.len() > 12 || !wide { 24. } else { 29. },
        ));
        if count > 0 {
            ui.label(RichText::new(format!("{enabled} of {count} enabled")).color(p.muted));
        }
        if wide {
            ui.add_space(6.);
            for kind in [
                Kind::Skin,
                Kind::Sound,
                Kind::Portrait,
                Kind::Effect,
                Kind::Hud,
                Kind::Other,
            ] {
                let n = groups.get(&kind).map_or(0, Vec::len);
                if kind == Kind::Other && n == 0 {
                    continue;
                }
                let active = self.category == Some(kind);
                let (row, r) = ui.allocate_exact_size(
                    vec2(rail, 34.),
                    if n > 0 {
                        Sense::click()
                    } else {
                        Sense::hover()
                    },
                );
                r.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        n > 0,
                        active,
                        kind.label(),
                    )
                });
                let ink = if active {
                    p.accent
                } else if n == 0 {
                    p.muted
                } else {
                    p.text
                };
                if n > 0 {
                    let hot = r.hovered() || r.has_focus();
                    if hot || active {
                        ui.painter()
                            .rect_filled(row, 5, if hot { p.hover } else { p.selected });
                    }
                    if r.on_hover_cursor(egui::CursorIcon::PointingHand).clicked() {
                        self.category = Some(kind);
                    }
                }
                kind.icon(ui.painter(), row.left_center() + vec2(20., 0.), ink);
                ui.painter().text(
                    row.left_center() + vec2(39., 0.),
                    Align2::LEFT_CENTER,
                    kind.label(),
                    FontId::proportional(15.),
                    ink,
                );
                ui.painter().text(
                    row.right_center() - vec2(14., 0.),
                    Align2::RIGHT_CENTER,
                    n.to_string(),
                    FontId::proportional(14.),
                    ink,
                );
            }
            ui.add_space(5.);
        } else if groups.len() > 1 {
            crate::dropdown::Dropdown::from_id_salt("hero category")
                .width(rail)
                .selected_text(self.category.unwrap().label())
                .show_ui(ui, |ui| {
                    for (&kind, entries) in groups {
                        ui.selectable_value(
                            &mut self.category,
                            Some(kind),
                            format!("{}  ·  {}", kind.label(), entries.len()),
                        );
                    }
                });
        }
        let browse = ui
            .add_sized([rail, 32.], egui::Button::new("Browse hero mods"))
            .clicked();
        if !wide {
            cards.set_top(cards.top().max(ui.min_rect().bottom() + 8.));
        }
        (cards, browse)
    }
}

impl App {
    pub fn wardrobe_view(&mut self, ui: &mut Ui, busy: bool) {
        let state = &mut self.wardrobe;
        let profile = self.library.profile();
        ui.add_space(12.);
        let preview_host = egui::Id::new(("wardrobe preview", self.library.active, state.tab, state.selected, state.category));
        if self.skin_preview.show_page(ui, preview_host) { return; }
        let hero = state.selected.filter(|&i| TARGETS[i].tab == Tab::Heroes);
        if state.selected.is_some() {
            let back = if hero.is_some() { "Back to Heroes" } else { "Back to World" };
            if crate::navigation::back_link(ui, back) {
                state.selected = None;
                state.scene = None;
                return;
            }
            ui.add_space(8.);
        } else {
            ui.horizontal_wrapped(|ui| {
                for (tab, name) in [
                    (Tab::Heroes, "Heroes"),
                    (Tab::World, "World"),
                    (Tab::Other, "Other mods"),
                ] {
                    if ui.selectable_label(state.tab == tab, name).clicked() {
                        if state.tab != tab {
                            state.query.clear();
                        }
                        state.tab = tab;
                        state.selected = None;
                    }
                }
            });
        }
        if !state.ready(ui.ctx(), &self.root, &profile.mods) {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label("Reading installed mods");
            });
            return;
        }
        if state.tab != Tab::Other && state.selected.is_none() {
            state.gallery(ui, &profile.mods);
            return;
        }
        let world = if state.selected.is_some() && hero.is_none() {
            Some(state.world_picker(ui))
        } else {
            None
        };
        let subject = state.selected;
        let mut categories = BTreeMap::<Kind, Vec<usize>>::new();
        for (n, group) in state.groups.iter().enumerate() {
            if !profile.mods[n].available() { continue; }
            let kind = subject.map_or_else(
                || group.targets.is_empty().then_some(Kind::Other),
                |i| group.targets.get(&i).copied(),
            );
            if let Some(kind) = kind {
                categories.entry(kind).or_default().push(n);
            }
        }
        let mut card_ui;
        let ui = if let Some(i) = hero {
            let (area, browse) = state.hero_layout(ui, i, &categories, &profile.mods);
            if browse {
                self.online.browse_hero(TARGETS[i].name);
                self.page = crate::Page::OnlineMods;
                return;
            }
            categories.retain(|kind, _| Some(*kind) == state.category);
            card_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("hero mods", i, state.category))
                    .max_rect(area),
            );
            &mut card_ui
        } else if let Some(area) = world {
            let i = subject.unwrap();
            card_ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("world mods", i))
                    .max_rect(area),
            );
            let total = categories.values().map(Vec::len).sum();
            let enabled = categories
                .values()
                .flatten()
                .filter(|&&n| profile.mods[n].enabled)
                .count();
            if state.world_heading(&mut card_ui, i, total, enabled) {
                self.online.browse_world(world_query(TARGETS[i].name));
                self.page = crate::Page::OnlineMods;
                return;
            }
            if total == 0 {
                return;
            }
            &mut card_ui
        } else {
            ui.separator();
            ui
        };
        if categories.is_empty() {
            if hero.is_some() {
                ui.label(crate::title("Installed mods", 22.));
                ui.weak("No mods installed for this hero.");
            } else {
                ui.weak("No installed mods here for this profile.");
            }
            return;
        }
        self.installed_media.update(ui.ctx());
        let catalog = online::crygup_catalog();
        let mut toggle = None;
        let mut wear = None;
        let mut undo = false;
        if state.wear_undo.as_ref().is_some_and(|s| !s.matches(profile)) {
            state.wear_undo = None;
        }
        if state.wear_undo.as_ref().is_some_and(|s| Some(s.hero) == hero) {
            undo = ui.add_enabled(!busy, egui::Button::new("Undo skin change")).clicked();
        }
        let mut action = None;
        crate::scroll::show(egui::ScrollArea::vertical()
            .id_salt(("wardrobe details", subject))
            .auto_shrink([false, false]), ui, |ui| {
                for (kind, entries) in categories {
                    if subject.is_some() {
                        ui.horizontal(|ui| {
                            let label = if subject.is_some_and(|i| {
                                matches!(TARGETS[i].name, "Icon Packs" | "Cursors")
                            }) {
                                "Installed mods"
                            } else {
                                kind.label()
                            };
                            ui.label(crate::title(label, 22.));
                            ui.weak(format!("{} installed", entries.len()));
                        });
                        ui.add_space(4.);
                    } else {
                        ui.label(
                            RichText::new(format!("{}  ·  {}", kind.label(), entries.len()))
                                .size(17.)
                                .color(colors(ui).accent),
                        );
                    }
                    online_view::cards(ui, true, &entries, |ui, &n, _| {
                        let item = &profile.mods[n];
                        let group = &state.groups[n];
                        let own = catalog.rows.iter().find(|r| r.installed_as(item));
                        let c = colors(ui);
                        ui.push_id(&item.folder, |ui| {
                            egui::Frame::new()
                                .fill(c.panel)
                                .corner_radius(6)
                                .inner_margin(10)
                                .show(ui, |ui| {
                                    ui.set_min_width(ui.available_width());
                                    let top = ui.vertical(|ui| {
                                        let rect = online_view::grid_image(ui);
                                        let icon_id = crate::installed_icon_id(item, own,
                                            self.installed_manifests.get(&item.folder).and_then(Option::as_ref));
                                        if icon_id.is_some() || item.origin.is_some() {
                                            self.installed_media.paint_icon(
                                                ui,
                                                item,
                                                rect,
                                                icon_id,
                                            );
                                        } else if let Some(i) = subject {
                                            state.portrait(ui, i, rect.shrink(5.));
                                        } else {
                                            crate::online_images::filter_icon(
                                                ui.ctx(),
                                                "Local Mods",
                                            )
                                            .paint_at(
                                                ui,
                                                Rect::from_center_size(
                                                    rect.center(),
                                                    vec2(40., 40.),
                                                ),
                                            );
                                        }
                                        ui.add(
                                            egui::Label::new(RichText::new(&item.name).size(15.))
                                                .truncate(),
                                        );
                                    });
                                    let hit = ui
                                        .interact(
                                            top.response.rect,
                                            ui.id().with("toggle mod"),
                                            Sense::click(),
                                        )
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .on_hover_text(format!(
                                            "{} {}",
                                            if item.enabled { "Disable" } else { "Enable" },
                                            item.name
                                        ));
                                    hit.context_menu(|ui| {
                                        if let Some(row) = own
                                            .cloned()
                                            .or_else(|| self.installed_media.listing(item))
                                        {
                                            crate::mod_menu::menu(
                                                ui,
                                                &row,
                                                &self.library.bookmarks, &self.library.bookmark_folders, &self.library.rules, &self.modpacks.mine, item.origin.as_ref().and_then(|o|o.package.as_deref()),
                                                busy,
                                                true,
                                                &mut action,
                                            );
                                        } else {
                                            ui.weak("This local mod has no online source.");
                                        }
                                    });
                                    let enabled = !busy && (item.enabled || group.error.is_none());
                                    if hit.clicked() && enabled {
                                        toggle = Some(n);
                                    }
                                    ui.horizontal(|ui| {
                                        if ui
                                            .add_enabled_ui(enabled, |ui| {
                                                settings::mod_switch(ui, &item.name, item.enabled)
                                            })
                                            .inner
                                        {
                                            toggle = Some(n);
                                        }
                                        ui.label(if item.enabled { "Enabled" } else { "Disabled" });
                                        if group.targets.len() > 1 {
                                            ui.weak("Shared mod").on_hover_text(format!(
                                                "This switch affects the whole mod, including {}.",
                                                group
                                                    .targets
                                                    .keys()
                                                    .map(|&i| TARGETS[i].name)
                                                    .collect::<Vec<_>>()
                                                    .join(", ")
                                            ));
                                        }
                                        if let Some(msg) = &group.error {
                                            ui.colored_label(c.error, "File error")
                                                .on_hover_text(msg);
                                        }
                                    });
                                    if kind == Kind::Skin {
                                        if let Some(hero) = hero
                                            && let Some(peers) = group.skin_conflicts.get(&hero)
                                            && (!item.enabled || peers.iter().any(|&p| profile.mods[p].enabled))
                                        {
                                            let button = ui.add_enabled(enabled, egui::Button::new("Wear this"));
                                            if button.clicked() { wear = Some((n, hero)); }
                                            button.on_hover_ui(|ui| {
                                                ui.label("Enable this skin.");
                                                for &p in peers.iter().filter(|&&p| profile.mods[p].enabled) {
                                                    ui.label(format!("Turn off {}", profile.mods[p].name));
                                                }
                                            });
                                        }
                                        self.skin_preview.installed_details(ui, preview_host, self.library.install.as_deref(), &self.root, item);
                                    }
                                });
                        });
                    });
                }
            });
        if undo {
            if let Some(change) = &state.wear_undo {
                let mut next = self.library.clone();
                change.restore(&mut next.profiles[next.active]);
                self.select_profile(next);
                if self.notice.is_none() { self.wardrobe.wear_undo = None; }
            }
        } else if let Some((selected, hero)) = wear {
            let mut next = self.library.clone();
            let change = WearUndo::wear(&mut next.profiles[next.active], hero, selected,
                &state.groups[selected].skin_conflicts[&hero]);
            self.select_profile(next);
            if self.notice.is_none() { self.wardrobe.wear_undo = Some(change); }
        } else if let Some(n) = toggle {
            let mut next = self.library.clone();
            let m = &mut next.mods_mut()[n];
            m.enabled = !m.enabled;
            self.select_profile(next);
        }
        self.catalog_action(ui.ctx(), action);
    }
}
