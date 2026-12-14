use super::{
    Edits,
    catalog::{ABILITIES, Catalog, Clip, GROUPS, HEROES, Kind},
    topics,
};
use crate::{colors, online_images};
use eframe::egui::{self, Align2, Button, FontId, Rect, RichText, ScrollArea, Sense, Ui, vec2};
use std::collections::BTreeMap;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Default)]
pub(super) enum Folder {
    #[default]
    Library,
    Edited,
    Hero(&'static str),
    Category(&'static str),
    Skills(&'static str),
    Clips(Kind),
}
impl Folder {
    fn contains(self, k: Kind) -> bool {
        match self {
            Self::Library | Self::Edited => true,
            Self::Hero(h) => k.hero == h,
            Self::Category(g) => k.group == g,
            Self::Skills(h) => k.hero == h && k.group == "Abilities",
            Self::Clips(kind) => {
                k.group == kind.group
                    && k.hero == kind.hero
                    && k.ability == kind.ability
                    && (kind.topic.is_empty() || k.topic == kind.topic)
                    && (kind.subject.is_empty() || k.subject == kind.subject)
            }
        }
    }
    fn label(self, parent: Self) -> &'static str {
        match self {
            Self::Library => "All sounds",
            Self::Edited => "Edited sounds",
            Self::Hero(h) | Self::Skills(h) => h,
            Self::Category(g) => g,
            Self::Clips(k) if !k.subject.is_empty() => k.subject,
            Self::Clips(k) if !k.topic.is_empty() => k.topic,
            Self::Clips(k) if !k.ability.is_empty() => k.ability,
            Self::Clips(k) if matches!(parent, Self::Category(_)) => {
                if k.hero.is_empty() {
                    "Shared sounds"
                } else {
                    k.hero
                }
            }
            Self::Clips(k) if k.group == "Abilities" => "Other abilities",
            Self::Clips(k) => k.group,
        }
    }
    fn group(self) -> &'static str {
        match self {
            Self::Category(g) => g,
            Self::Clips(k) => k.group,
            _ => "",
        }
    }

    fn portrait(self, parent: Self) -> Option<&'static str> {
        match self {
            Self::Hero(h) | Self::Skills(h) => Some(h),
            Self::Clips(k) if !k.hero.is_empty() && self.label(parent) == k.hero => Some(k.hero),
            Self::Clips(k) if !k.subject.is_empty() && HEROES.values().any(|&h| h == k.subject) => {
                Some(k.subject)
            }
            _ => None,
        }
    }
}

#[derive(Default)]
pub(super) struct Icons(BTreeMap<String, Option<egui::TextureHandle>>);
impl Icons {
    fn paint(&mut self, ui: &Ui, cat: &Catalog, rect: Rect, node: Folder, parent: Folder) {
        if let Some(name) = node.portrait(parent) {
            online_images::filter_icon(ui.ctx(), name).paint_at(ui, rect);
            return;
        }
        let texture_for = |name| {
            GROUPS
                .iter()
                .chain(topics::ICONS)
                .find(|(s, _)| *s == name)
                .map(|&(_, k)| k)
        };
        let topic = if let Folder::Clips(k) = node {
            k.topic
        } else {
            ""
        };
        let mut key = texture_for(node.label(parent))
            .or_else(|| texture_for(topic))
            .or_else(|| texture_for(node.group()))
            .unwrap_or("icons/logo_deadlock_mark_only_png")
            .to_owned();
        if let Folder::Clips(k) = node
            && (!k.ability.is_empty() || k.topic == "Abilities")
            && let Some(a) = ABILITIES
                .get(k.hero)
                .and_then(|v| v.iter().find(|a| a.name == node.label(parent)))
        {
            key = format!("hud/abilities/{}_psd", a.icon);
        }
        let texture = self.0.entry(key.clone()).or_insert_with(|| {
            cat.icon(&key).map(|image| {
                ui.ctx()
                    .load_texture(&key, image, egui::TextureOptions::LINEAR)
            })
        });
        if let Some(t) = texture {
            let size = t.size_vec2();
            let area =
                Rect::from_center_size(rect.center(), size * (rect.width() / size.max_elem()));
            ui.painter().image(
                t.id(),
                area,
                Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1., 1.)),
                colors(ui).accent,
            );
        } else {
            online_images::filter_icon(ui.ctx(), "Deadlock").paint_at(ui, rect);
        }
    }
}

struct Section {
    name: &'static str,
    cards: Vec<(Folder, usize)>,
}

fn subfolders(cat: &Catalog, base: Kind) -> Vec<Section> {
    if !base.subject.is_empty() || base.group == "Abilities" {
        return vec![];
    }
    let parent = Folder::Clips(base);
    let mut children = BTreeMap::<Kind, usize>::new();
    for &(mut k, count) in &cat.kinds {
        if parent.contains(k) {
            if base.topic.is_empty() {
                k.subject = "";
            }
            *children.entry(k).or_default() += count;
        }
    }
    if children.len() == 1 {
        let (&only, _) = children.first_key_value().unwrap();
        // Skip a redundant topic level without hiding any of its subjects.
        return if base.topic.is_empty() && !only.topic.is_empty() {
            subfolders(cat, only)
        } else {
            vec![]
        };
    }
    let name = if base.topic.is_empty() {
        base.group
    } else {
        base.topic
    };
    let (heroes, mut groups): (Vec<_>, Vec<_>) = children
        .into_iter()
        .map(|(kind, n)| (Folder::Clips(kind), n))
        .partition(|(node, _)| node.portrait(parent).is_some());
    groups.sort_by_key(|(node, _)| node.label(parent) != "General");
    let mut out = Vec::new();
    if !groups.is_empty() {
        out.push(Section {
            name,
            cards: groups,
        });
    }
    if !heroes.is_empty() {
        out.push(Section {
            name: "Heroes",
            cards: heroes,
        });
    }
    out
}

fn sections(cat: &Catalog, parent: Folder) -> Vec<Section> {
    if let Folder::Clips(k) = parent {
        return subfolders(cat, k);
    }
    let mut heroes = BTreeMap::<_, usize>::new();
    let mut counts = BTreeMap::<_, usize>::new();
    let mut skills = BTreeMap::<_, usize>::new();
    for &(k, count) in cat.kinds.iter().filter(|(k, _)| parent.contains(*k)) {
        *heroes.entry(k.hero).or_default() += count;
        *counts.entry(k.group).or_default() += count;
        if k.group == "Abilities" {
            *skills.entry(k.ability).or_default() += count;
        }
    }
    let mut out = Vec::new();
    match parent {
        Folder::Library | Folder::Category(_) => {
            let shared = heroes.remove("");
            if heroes.is_empty()
                && let Folder::Category(group) = parent
            {
                return subfolders(
                    cat,
                    Kind {
                        group,
                        ..Kind::default()
                    },
                );
            }
            if parent == Folder::Library {
                out.push(Section {
                    name: "Categories",
                    cards: GROUPS
                        .iter()
                        .filter_map(|&(group, _)| {
                            counts.get(group).map(|&n| (Folder::Category(group), n))
                        })
                        .collect(),
                });
            }
            if !heroes.is_empty() {
                let group = parent.group();
                let mut cards: Vec<_> = heroes
                    .into_iter()
                    .map(|(hero, n)| {
                        (
                            match group {
                                "" => Folder::Hero(hero),
                                "Abilities" => Folder::Skills(hero),
                                _ => Folder::Clips(Kind {
                                    hero,
                                    group,
                                    ..Default::default()
                                }),
                            },
                            n,
                        )
                    })
                    .collect();
                if let Some(n) = shared
                    && !group.is_empty()
                {
                    cards.push((
                        Folder::Clips(Kind {
                            group,
                            ..Default::default()
                        }),
                        n,
                    ));
                }
                out.push(Section {
                    name: "Heroes",
                    cards,
                });
            }
        }
        Folder::Hero(hero) | Folder::Skills(hero) => {
            let mut cards = vec![];
            for ability in ABILITIES
                .get(hero)
                .into_iter()
                .flatten()
                .map(|a| a.name)
                .chain([""])
            {
                if let Some(&n) = skills.get(ability) {
                    cards.push((
                        Folder::Clips(Kind {
                            group: "Abilities",
                            hero,
                            ability,
                            ..Kind::default()
                        }),
                        n,
                    ));
                }
            }
            out.push(Section {
                name: "Abilities",
                cards,
            });
            let cards = GROUPS
                .iter()
                .filter(|&&(g, _)| g != "Abilities")
                .filter_map(|&(group, _)| {
                    counts.get(group).map(|&n| {
                        (
                            Folder::Clips(Kind {
                                group,
                                hero,
                                ..Default::default()
                            }),
                            n,
                        )
                    })
                })
                .collect();
            out.push(Section {
                name: "Other sounds",
                cards,
            });
        }
        _ => {}
    }
    out.retain(|s| !s.cards.is_empty());
    out
}

#[derive(Default)]
pub(super) struct Browser {
    pub query: String,
    pub selected: Option<Clip>,
    pub folder: Folder,
    back: Vec<Folder>,
    forward: Vec<Folder>,
    sections: Option<Vec<Section>>,
    shortcut: Option<Folder>,
    filtered: Vec<u32>,
    missing: Vec<Clip>,
}
impl Browser {
    pub fn invalidate(&mut self) {
        self.sections = None;
        self.shortcut = None;
        self.filtered = vec![];
        self.missing = vec![];
    }
    fn visit(&mut self, node: Folder) {
        self.query.clear();
        self.selected = None;
        self.folder = node;
        self.invalidate();
    }
    pub fn open(&mut self, node: Folder) {
        self.back.push(self.folder);
        self.forward.clear();
        self.visit(node);
    }
    pub fn navigate(&mut self, step: isize) -> bool {
        if step < 0 && !self.query.is_empty() {
            self.visit(self.folder);
            return true;
        }
        let (from, to) = if step < 0 {
            (&mut self.back, &mut self.forward)
        } else {
            (&mut self.forward, &mut self.back)
        };
        let Some(next) = from.pop() else {
            return false;
        };
        to.push(self.folder);
        self.visit(next);
        true
    }
    pub fn browsing(&self) -> bool {
        self.sections.as_ref().is_none_or(|s| !s.is_empty())
    }
    fn find(&mut self, cat: &Catalog, edits: Option<&Edits>) {
        let query = self.query.to_lowercase();
        let words: Vec<_> = query.split_whitespace().collect();
        let terms = |k: Kind| {
            if words.is_empty() {
                String::new()
            } else {
                format!(
                    "{} {} {} {} {}",
                    k.hero, k.ability, k.group, k.topic, k.subject
                )
                .to_lowercase()
            }
        };
        let matches = |path: &str, info: &str| {
            words.iter().all(|word| {
                path.contains(word)
                    || info.contains(word)
                    || match *word {
                        "loop" => path.contains("_lp"),
                        "projectile" => path.contains("_proj"),
                        _ => false,
                    }
            })
        };
        self.filtered.clear();
        self.missing.clear();
        if self.folder == Folder::Edited {
            for path in edits.into_iter().flat_map(|e| e.keys()) {
                if !matches(path, &terms(Kind::of(path))) {
                    continue;
                }
                if let Some(i) = cat.index(path) {
                    self.filtered.push(i);
                } else {
                    self.missing.push(Clip::new(path));
                }
            }
        } else {
            let included: Vec<_> = cat
                .kinds
                .iter()
                .map(|&(k, _)| self.folder.contains(k).then(|| terms(k)))
                .collect();
            self.filtered.extend(
                cat.keys().filter_map(|(i, key, kind)| {
                    matches(key, included[kind].as_ref()?).then_some(i)
                }),
            );
        }
        if !self.selected.as_ref().is_some_and(|c| {
            cat.index(&c.path)
                .is_some_and(|i| self.filtered.binary_search(&i).is_ok())
                || self.missing.contains(c)
        }) {
            self.selected = self
                .filtered
                .first()
                .map(|&i| cat.clip(i))
                .or_else(|| self.missing.first().cloned());
        }
    }

    pub fn controls(
        &mut self,
        ui: &mut Ui,
        cat: &Catalog,
        edits: Option<&Edits>,
        icons: &mut Icons,
    ) -> bool {
        let can_return = !self.back.is_empty() || !self.query.is_empty();
        let current = ui.memory(|m| {
            m.top_modal_layer()
                .is_none_or(|layer| layer == ui.layer_id())
        });
        if current && !egui::Popup::is_any_open(ui.ctx()) {
            let step = ui.input_mut(|i| {
                if (can_return && i.consume_key(egui::Modifiers::NONE, egui::Key::Escape))
                    || (edits.is_none() && i.pointer.button_pressed(egui::PointerButton::Extra1))
                {
                    -1
                } else if edits.is_none() && i.pointer.button_pressed(egui::PointerButton::Extra2) {
                    1
                } else {
                    0
                }
            });
            if step != 0 {
                self.navigate(step);
            }
        }
        if self.folder != Folder::Library {
            ui.horizontal_wrapped(|ui| {
                if crate::navigation::back_link(ui, "Back") {
                    self.navigate(-1);
                    return;
                }
                let mut parent = Folder::Library;
                let mut jump = None;
                for (i, node) in self.back.iter().enumerate() {
                    let label = node.label(parent);
                    let link = if matches!(node, Folder::Library | Folder::Edited) {
                        ui.selectable_label(false, label)
                    } else {
                        let id = ui.id().with(("crumb", i));
                        let side = if node.portrait(parent).is_some() {
                            28.
                        } else {
                            20.
                        };
                        let icon = egui::Atom::custom(id, vec2(side, side));
                        let button = Button::selectable(false, (icon, label)).atom_ui(ui);
                        if let Some(rect) = button.rect(id) {
                            icons.paint(ui, cat, rect, *node, parent);
                        }
                        button.response
                    };
                    if link
                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                        .clicked()
                    {
                        jump = Some(i);
                    }
                    parent = *node;
                    ui.colored_label(colors(ui).muted, "›");
                }
                let name = RichText::new(self.folder.label(parent))
                    .color(colors(ui).accent)
                    .size(16.);
                if self.folder == Folder::Edited {
                    ui.label(name);
                } else {
                    let id = ui.id().with("current sound folder");
                    let side = if self.folder.portrait(parent).is_some() {
                        28.
                    } else {
                        24.
                    };
                    let icon = egui::Atom::custom(id, vec2(side, side));
                    let item = egui::AtomLayout::new((icon, name)).show(ui);
                    if let Some(rect) = item.rect(id) {
                        icons.paint(ui, cat, rect, self.folder, parent);
                    }
                }
                if let Some(n) = jump {
                    self.query.clear();
                    while self.back.len() > n {
                        self.navigate(-1);
                    }
                }
            });
            ui.add_space(6.);
        }
        let changed = ui
            .horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.;
                let right = if edits.is_some() { 118. } else { 0. };
                let clear = if self.query.is_empty() { 0. } else { 42. };
                let width = (ui.available_width() - right - clear).max(54.);
                let hint = if self.folder == Folder::Library && width > 260. {
                    "Search heroes, abilities or sounds"
                } else {
                    "Search sounds"
                };
                let typed =
                    crate::online_view::catalog_search(ui, width, &mut self.query, hint).changed();
                if clear > 0.
                    && ui
                        .add_sized([34., 34.], Button::new("×"))
                        .on_hover_text("Clear search")
                        .clicked()
                {
                    self.query.clear();
                    return true;
                }
                if let Some(edits) = edits {
                    let active = self.folder == Folder::Edited;
                    if ui
                        .add_sized(
                            [110., 34.],
                            Button::new(format!("Edited ({})", edits.len())).selected(active),
                        )
                        .on_hover_text("Edited sounds in this profile")
                        .clicked()
                    {
                        if active {
                            self.query.clear();
                            self.navigate(-1);
                        } else {
                            self.open(Folder::Edited);
                        }
                    }
                }
                typed
            })
            .inner;
        if changed {
            self.selected = None;
        }
        if changed || self.sections.is_none() {
            let folders = sections(cat, self.folder);
            let term = self.query.trim().to_lowercase();
            self.shortcut = None;
            if term.is_empty() {
                self.sections = Some(folders);
            } else {
                // Keep a hero or category reachable by name without hiding matching clips.
                let mut candidates = folders
                    .iter()
                    .flat_map(|section| section.cards.iter())
                    .map(|(node, _)| *node)
                    .filter(|node| node.label(self.folder).to_lowercase().contains(&term));
                if let Some(first) = candidates.next()
                    && candidates.next().is_none()
                {
                    self.shortcut = Some(first);
                }
                self.sections = Some(vec![]);
            }
            if !self.browsing() {
                self.find(cat, edits);
            } else {
                self.selected = None;
            }
        }
        if let Some(node) = self.shortcut {
            ui.add_space(4.);
            ui.horizontal(|ui| {
                let (_, rect) = ui.allocate_space(vec2(24., 24.));
                icons.paint(ui, cat, rect, node, self.folder);
                if ui
                    .button(format!("Browse {}", node.label(self.folder)))
                    .clicked()
                {
                    self.open(node);
                    ui.ctx().request_repaint();
                }
            });
        }
        changed
    }

    fn cards(&mut self, ui: &mut Ui, cat: &Catalog, icons: &mut Icons, base: egui::Color32) {
        let p = colors(ui);
        let mut clicked = None;
        crate::scroll::show(ScrollArea::vertical()
            .id_salt(("sound folders", self.folder))
            .auto_shrink([false, false]), ui, |ui| {
                let cols = ((ui.available_width() + 8.) / 208.).floor().max(1.) as usize;
                let width = ((ui.available_width() + 8.) / cols as f32 - 8.).floor();
                ui.spacing_mut().item_spacing = vec2(8., 8.);
                for section in self.sections.iter().flatten() {
                    ui.add_space(4.);
                    ui.label(crate::title(section.name, 20.));
                    for row in section.cards.chunks(cols) {
                        ui.horizontal(|ui| {
                            for &(node, n) in row {
                                let (r, button) =
                                    ui.allocate_exact_size(vec2(width, 70.), Sense::click());
                                if !ui.is_rect_visible(r) {
                                    continue;
                                }
                                let button = button.on_hover_cursor(egui::CursorIcon::PointingHand);
                                let name = node.label(self.folder);
                                button.widget_info(|| {
                                    egui::WidgetInfo::labeled(egui::WidgetType::Button, true, name)
                                });
                                let hover = button.hovered() || button.has_focus();
                                ui.painter()
                                    .rect_filled(r, 6, if hover { p.hover } else { base });
                                let side = if node.portrait(self.folder).is_some() {
                                    54.
                                } else {
                                    40.
                                };
                                let art = Rect::from_center_size(
                                    r.left_center() + vec2(33., 0.),
                                    vec2(side, side),
                                );
                                icons.paint(ui, cat, art, node, self.folder);
                                let mut text = r.shrink2(vec2(10., 2.));
                                text.set_left(art.right() + 11.);
                                let painter = ui.painter_at(text);
                                let ink = if hover { p.accent } else { p.text };
                                let label = painter.layout(
                                    name.to_owned(),
                                    FontId::proportional(15.5),
                                    ink,
                                    text.width(),
                                );
                                let h = label.size().y;
                                let top = text.left_center() - vec2(0., (h + 19.) / 2.);
                                painter.galley(top, label, ink);
                                let count = match n {
                                    1 => "1 sound".into(),
                                    2..1000 => format!("{n} sounds"),
                                    _ => format!("{},{:03} sounds", n / 1000, n % 1000),
                                };
                                painter.text(
                                    top + vec2(0., h + 2.),
                                    Align2::LEFT_TOP,
                                    count,
                                    FontId::proportional(13.),
                                    p.muted,
                                );
                                if button.clicked() {
                                    clicked = Some(node);
                                }
                            }
                        });
                    }
                    ui.add_space(12.);
                }
            });
        if let Some(node) = clicked {
            self.open(node);
            ui.ctx().request_repaint();
        }
    }

    pub fn rows(
        &mut self,
        ui: &mut Ui,
        cat: &Catalog,
        edits: Option<&Edits>,
        icons: &mut Icons,
        reset: bool,
    ) {
        let p = colors(ui);
        let base = if edits.is_none() { p.base } else { p.panel };
        if self.browsing() {
            self.cards(ui, cat, icons, base);
            return;
        }
        let n = self.filtered.len() + self.missing.len();
        if n == 0 {
            ui.colored_label(
                p.muted,
                if self.folder == Folder::Edited && edits.is_some_and(Edits::is_empty) {
                    "No edited sounds in this profile."
                } else {
                    "No matching sounds."
                },
            );
            return;
        }
        ui.spacing_mut().item_spacing.y = 5.;
        let mut scroll = ScrollArea::vertical()
            .id_salt(("game sounds", self.folder))
            .auto_shrink([false, false]);
        if reset {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        crate::scroll::show_rows(scroll, ui, 50., n, |ui, range| {
            for i in range {
                let c = &self.filtered.get(i).map_or_else(
                    || self.missing[i - self.filtered.len()].clone(),
                    |&id| cat.clip(id),
                );
                let (rect, response) =
                    ui.allocate_exact_size(vec2(ui.available_width(), 50.), Sense::click());
                let response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
                if response.clicked() {
                    self.selected = Some(c.clone());
                }
                let active = self.selected.as_ref() == Some(c);
                let modified = edits.and_then(|e| e.get(c.path.as_ref()));
                let name = c.title();
                response.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::SelectableLabel,
                        true,
                        active,
                        &name,
                    )
                });
                let bg = if active {
                    p.selected
                } else if response.hovered() {
                    p.hover
                } else {
                    base
                };
                ui.painter().rect_filled(rect, 5, bg);
                let mut text = rect.shrink2(vec2(14., 0.));
                if let Some(edit) = modified {
                    let status = if edit.enabled && edit.volume > 0 {
                        "Edited"
                    } else {
                        "Muted"
                    };
                    ui.painter().text(
                        text.right_center(),
                        Align2::RIGHT_CENTER,
                        status,
                        FontId::proportional(13.),
                        p.accent,
                    );
                    text.set_right(text.right() - 56.);
                }
                let painter = ui.painter_at(text);
                painter.text(
                    text.left_center() - vec2(0., 9.),
                    Align2::LEFT_CENTER,
                    name,
                    FontId::proportional(15.),
                    if active { p.accent } else { p.text },
                );
                painter.text(
                    text.left_center() + vec2(0., 10.),
                    Align2::LEFT_CENTER,
                    c.label(),
                    FontId::proportional(13.),
                    p.muted,
                );
                response.on_hover_text(c.path.as_ref());
            }
        });
    }
}
