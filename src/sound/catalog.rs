use super::{Edit, GAME_ARCHIVE, Source, topics};
use crate::vpk::{self, Archive, Resource, Result};
use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, LazyLock},
};

pub(super) const GROUPS: [(&str, &str); 12] = [
    ("Abilities", "control_icons/mod_track_tech_psd"),
    ("Voice lines", "icons/voice_chat_icon_psd"),
    ("Weapons", "hud/abilities/wraith_aura_psd"),
    ("Movement", "hud/abilities/bull_charge_psd"),
    ("Announcers", "control_icons/broadcast_psd"),
    ("Music", "control_icons/arrow_solid_right_png"),
    ("Ambience", "hud/abilities/giga_storm_psd"),
    ("Items", "control_icons/mod_track_weapon_psd"),
    ("NPCs", "getting_started/map_t2_png"),
    ("Interface", "control_icons/hamburger_png"),
    ("World", "icons/logo_deadlock_mark_only_png"),
    ("Other", "control_icons/shuffle_psd"),
];
pub(super) static HEROES: LazyLock<BTreeMap<&str, &str>> = LazyLock::new(|| {
    crate::wardrobe::hero_aliases()
        .chain([("mokrill", "Mo & Krill"), ("dynano", "Dynamo")])
        .collect()
});

// Slot order, English names and texture paths come from Deadlock's hero and ability data.
// Sound aliases include older internal names that the game still uses.
pub(super) struct Ability {
    pub name: &'static str,
    pub icon: &'static str,
    tags: &'static str,
}
pub(super) static ABILITIES: LazyLock<BTreeMap<&str, Vec<Ability>>> = LazyLock::new(|| {
    let mut heroes = BTreeMap::<_, Vec<_>>::new();
    for row in include_str!("abilities.txt").lines() {
        let mut fields = row.split('|');
        heroes
            .entry(fields.next().unwrap())
            .or_default()
            .push(Ability {
                name: fields.next().unwrap(),
                icon: fields.next().unwrap(),
                tags: fields.next().unwrap(),
            });
    }
    heroes
});

fn without_hero<'a>(text: &'a str, hero: &str) -> &'a str {
    text.split_once('_')
        .filter(|(a, _)| HEROES.get(a) == Some(&hero))
        .map_or(text, |(_, rest)| rest)
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
pub(super) struct Kind {
    pub group: &'static str,
    pub hero: &'static str,
    pub ability: &'static str,
    pub topic: &'static str,
    pub subject: &'static str,
}
impl Kind {
    pub fn of(key: &str) -> Self {
        let (folder, filename) = key.rsplit_once('/').unwrap_or(("", key));
        let mut parts = folder.trim_start_matches("sounds/").split('/');
        let group = match parts.next().unwrap_or_default() {
            "vo" if folder.starts_with("sounds/vo/announcer") => "Announcers",
            "vo" => "Voice lines",
            "abilities" => "Abilities",
            "weapons" => "Weapons",
            "player" => "Movement",
            "mods" => "Items",
            "ui" | "hit_indicators" => "Interface",
            "ambient" | "ambience" => "Ambience",
            "music" => "Music",
            "npc" => "NPCs",
            "world" | "physics" | "environmental_hazard" => "World",
            _ => "Other",
        };
        let hero = parts
            .find_map(|alias| HEROES.get(alias))
            .copied()
            .unwrap_or_default();
        let mut ability = "";
        if group == "Abilities"
            && let Some(actions) = ABILITIES.get(hero)
        {
            let path = key.splitn(4, '/').last().unwrap_or(key);
            let path = without_hero(path, hero);
            let mut longest = 0;
            for a in actions {
                for tag in a.tags.split_whitespace() {
                    if tag.len() > longest && path.starts_with(tag) {
                        longest = tag.len();
                        ability = a.name;
                    }
                }
            }
        }
        let name = without_hero(filename.trim_end_matches(".vsnd_c"), hero);
        let (topic, subject) = topics::classify(group, hero, folder, name);
        Self {
            hero,
            group,
            ability,
            topic,
            subject,
        }
    }
}

// Only selected or visible rows need display strings.
#[derive(Clone, PartialEq)]
pub(super) struct Clip {
    pub path: Arc<str>,
    pub kind: Kind,
}
impl Clip {
    pub fn new(key: &str) -> Self {
        Self {
            path: Arc::from(key),
            kind: Kind::of(key),
        }
    }
    pub fn title(&self) -> String {
        let filename = self
            .path
            .trim_end_matches(".vsnd_c")
            .rsplit('/')
            .next()
            .unwrap();
        let mut name = without_hero(filename, self.kind.hero);
        if self.kind.topic == "Conversations"
            && self.kind.subject != "Other heroes"
            && let Some((cast, line)) = name.rsplit_once("_convo")
            && let Some((id, part)) = line.split_once('_')
        {
            let variant = if cast.ends_with("_troubadour") {
                " · Troubadour"
            } else if cast.ends_with("_oathkeeper") {
                " · Oathkeeper"
            } else {
                ""
            };
            return format!(
                "Conversation {id} · Line {}{variant}",
                part.replace('_', " ")
            );
        }
        if !self.kind.ability.is_empty()
            && let Some((slot, rest)) = name.split_once('_')
            && matches!(slot, "a1" | "a2" | "a3" | "a4")
        {
            name = rest;
        }
        let mut title = name
            .split('_')
            .map(|word| match word {
                "lp" => "loop",
                "proj" => "projectile",
                "wpn" => "weapon",
                "anyhero" | "anyhereo" => "any hero",
                "power1" | "power2" | "power3" | "power4"
                    if self.kind.topic == "Abilities" && self.kind.subject != "General" =>
                {
                    self.kind.subject
                }
                alias if self.kind.group == "Voice lines" && HEROES.contains_key(alias) => {
                    HEROES[alias]
                }
                other => other,
            })
            .collect::<Vec<_>>()
            .join(" ");
        if let Some(first) = title.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        title
    }
    pub fn label(&self) -> String {
        let k = self.kind;
        if !k.topic.is_empty() {
            let root = if k.hero.is_empty() { k.group } else { k.hero };
            return if k.subject.is_empty() || k.subject == k.topic {
                format!("{root}  ·  {}", k.topic)
            } else {
                format!("{root}  ·  {}  ·  {}", k.topic, k.subject)
            };
        }
        if !k.hero.is_empty() {
            return format!(
                "{}  ·  {}",
                k.hero,
                if k.ability.is_empty() {
                    k.group
                } else {
                    k.ability
                }
            );
        }
        let dir = self
            .path
            .trim_start_matches("sounds/")
            .rsplit_once('/')
            .map_or("", |(s, _)| s);
        match dir.split_once('/') {
            Some((_, rest)) => format!("{}  ·  {}", k.group, rest.replace('_', " ")),
            None => k.group.to_owned(),
        }
    }
}

// A single path buffer and compact rows replace one map and two strings per clip.
// inspect bounds each name to 4 KiB and the total path bytes to 128 MiB.
struct Entry {
    data: Resource,
    pos: u32,
    len: u16,
    kind: u16,
}
impl Entry {
    fn key<'a>(&self, names: &'a str) -> &'a str {
        let start = self.pos as usize;
        &names[start..start + self.len as usize]
    }
}

pub(super) struct Catalog {
    archive: Archive,
    entries: Box<[Entry]>,
    paths: Box<str>,
    pub kinds: Vec<(Kind, usize)>,
}
impl Catalog {
    pub fn load(install: &Path) -> Result<Arc<Self>> {
        let mut paths = String::new();
        let mut entries = Vec::new();
        let mut glyphs = BTreeMap::new();
        let mut archive = Archive::scan(&install.join(GAME_ARCHIVE), |dir, name, ext, data| {
            if ext == b"vsnd_c" && dir.starts_with(b"sounds/") {
                let key = vpk::resource_name(dir, name, ext);
                entries.push(Entry {
                    pos: paths.len() as u32,
                    len: key.len() as u16,
                    data,
                    kind: 0,
                });
                paths.push_str(&key);
            } else if ext == b"vtex_c" && dir.starts_with(b"panorama/images/") {
                let key = vpk::resource_name(dir, name, ext);
                let icon = key
                    .trim_start_matches("panorama/images/")
                    .trim_end_matches(".vtex_c");
                if icon.starts_with("hud/abilities/")
                    || GROUPS.iter().chain(topics::ICONS).any(|&(_, k)| k == icon)
                {
                    glyphs.insert(icon.to_owned(), data);
                }
            }
        })?;
        archive.entries = glyphs;
        let mut kinds = Vec::new();
        let mut by_kind = BTreeMap::new();
        let mut i = 0;
        while i < entries.len() {
            let row = &mut entries[i];
            // Exclude small containers that link to other clips but have no audio.
            if row.data.size + (row.data.preload as usize) < 8192 {
                let bytes = archive.read(&row.data, 8192)?;
                if bytes.get(..4) == Some(&(bytes.len() as u32).to_le_bytes()[..]) {
                    entries.swap_remove(i);
                    continue;
                }
            }
            let kind = Kind::of(row.key(&paths));
            let n = *by_kind.entry(kind).or_insert_with(|| {
                kinds.push((kind, 0));
                kinds.len() - 1
            });
            kinds[n].1 += 1;
            row.kind = u16::try_from(n)?;
            i += 1;
        }
        entries.sort_unstable_by(|a, b| a.key(&paths).cmp(b.key(&paths)));
        if entries
            .windows(2)
            .any(|w| w[0].key(&paths) == w[1].key(&paths))
        {
            return Err("Duplicate sound paths in Deadlock's archive.".into());
        }
        Ok(Arc::new(Self {
            archive,
            entries: entries.into_boxed_slice(),
            paths: paths.into_boxed_str(),
            kinds,
        }))
    }

    pub fn index(&self, key: &str) -> Option<u32> {
        self.entries
            .binary_search_by(|row| row.key(&self.paths).cmp(key))
            .ok()
            .map(|i| i as u32)
    }
    pub fn keys(&self) -> impl Iterator<Item = (u32, &str, usize)> {
        self.entries
            .iter()
            .enumerate()
            .map(|(i, row)| (i as u32, row.key(&self.paths), row.kind as usize))
    }
    pub fn clip(&self, id: u32) -> Clip {
        let row = &self.entries[id as usize];
        Clip {
            path: Arc::from(row.key(&self.paths)),
            kind: self.kinds[row.kind as usize].0,
        }
    }
    pub fn selected(&self, key: &str, edit: &Edit) -> Archive {
        let mut entries = BTreeMap::new();
        let mut add = |path: &str| {
            if let Some(i) = self.index(path) {
                entries.insert(path.to_owned(), self.entries[i as usize].data);
            }
        };
        add(key);
        if let Source::Game(path) = &edit.source {
            add(path);
        }
        self.archive.with_entries(entries)
    }
    pub fn icon(&self, key: &str) -> Option<eframe::egui::ColorImage> {
        let data = self
            .archive
            .read(self.archive.entries.get(key)?, 2 << 20)
            .ok()?;
        let tex = heatel::Texture::parse(&data).ok()?;
        if tex.width() > 1024 || tex.height() > 1024 {
            return None;
        }
        let mut image =
            image::RgbaImage::from_raw(tex.width(), tex.height(), tex.to_rgba8().ok()?)?;
        // Remove the map padding from the centered markers.
        if image.dimensions() == (64, 64) {
            let pad = match key {
                "minimap/neutral_vault_psd" => 18,
                "minimap/neutral_large_psd" => 12,
                _ => 0,
            };
            if pad != 0 {
                let edge = 64 - pad * 2;
                image = image::imageops::crop_imm(&image, pad, pad, edge, edge).to_image();
            }
        }
        let dim = image.width().max(image.height()).max(64);
        let small = image::imageops::thumbnail(
            &image,
            (image.width() * 64 / dim).max(1),
            (image.height() * 64 / dim).max(1),
        );
        let size = [small.width() as usize, small.height() as usize];
        let colors = small
            .pixels()
            .map(|p| {
                let alpha = match key {
                    "getting_started/map_t2_png" => p[3].min(p[0]),
                    // Keep the dark cutouts inside Deadlock's teal map icons.
                    "minimap/minimap_icon_koth_png" | "minimap/minimap_shop_psd" => p[3].min(p[1]),
                    _ => p[3],
                };
                eframe::egui::Color32::from_white_alpha(alpha)
            })
            .collect();
        Some(eframe::egui::ColorImage::new(size, colors))
    }
}
