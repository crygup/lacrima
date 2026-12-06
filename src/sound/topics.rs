use super::catalog::{ABILITIES, HEROES};
use std::{collections::BTreeMap, sync::LazyLock};

type Topic = (&'static str, &'static str);

// Sound directories often use older item names.
static ITEMS: LazyLock<BTreeMap<&str, &str>> = LazyLock::new(|| {
    include_str!("items.txt")
        .lines()
        .filter_map(|s| s.split_once('|'))
        .collect()
});

pub(super) const ICONS: &[(&str, &str)] = &[
    ("Conversations", "minimap/minimap_speech_psd"),
    ("Kills", "hud/kill_feed_crosshair_png"),
    ("Kill streaks", "hud/abilities/shiv/shiv_killing_blow_psd"),
    ("Pings", "hud/ping_icon_psd"),
    ("Hero interactions", "control_icons/addfriend_png"),
    ("Hero selection", "control_icons/star_png"),
    ("Pain & death", "hud/death_icon_png"),
    ("Effort", "hud/melee_icon_psd"),
    ("Bullet impacts", "hud/kill_feed_crosshair_png"),
    ("Breakables", "minimap/item_crate_spawn_psd"),
    ("King of the Hill", "minimap/minimap_icon_koth_png"),
    ("Hazards", "control_icons/warning_alt_png"),
    ("Soul dealer", "minimap/minimap_shop_psd"),
    ("Ziplines", "hud/zipline_icon_psd"),
    ("Teleporters", "hud/teleport_icon_psd"),
    ("Soul Urn", "minimap/soul_jar_marker_psd"),
    ("Power-ups", "minimap/powerup_souls_png"),
    ("Sinner's Sacrifice", "minimap/neutral_vault_psd"),
    ("Shop", "minimap/minimap_shop_psd"),
    ("Reloads", "hud/reticle_ammo_icon_psd"),
    ("Neutral camps", "minimap/neutral_large_psd"),
];

fn first(s: &str) -> &str {
    s.split('_').next().unwrap_or(s)
}

fn partner(name: &str, speaker: &str) -> Option<&'static str> {
    name.split('_').find_map(|word| {
        let word = word.trim_end_matches("-imported");
        if matches!(
            word,
            "cadence" | "deadair" | "fathom" | "operative" | "slork" | "trapper" | "wrecker"
        ) {
            return Some("Other heroes");
        }
        HEROES.get(word).copied().filter(|h| *h != speaker)
    })
}

fn voice(hero: &str, name: &str) -> Topic {
    let name = match name.split_once('_') {
        Some(("henry" | "savannah" | "hs" | "asleep" | "wolf", line)) => line,
        _ => name,
    };
    match first(name) {
        "match" if name.contains("_convo") => (
            "Conversations",
            partner(name, hero).unwrap_or("Other heroes"),
        ),
        "kill" => ("Kills", partner(name, hero).unwrap_or("General")),
        "killstreak" => ("Kills", "Kill streaks"),
        "end" if name == "end_streak" => ("Kills", "Kill streaks"),
        "ping" => {
            let action = name.trim_start_matches("ping_");
            let target = partner(action, hero).unwrap_or_else(|| {
                if action
                    .split('_')
                    .any(|s| matches!(s, "blue" | "green" | "yellow" | "orange" | "lane"))
                {
                    "Lanes"
                } else if action.trim_start_matches("use_").starts_with("ability") {
                    "Abilities"
                } else if action.starts_with("use_")
                    || action.starts_with("item_")
                    || action.ends_with("_almost_ready")
                    || action.ends_with("_not_ready")
                {
                    "Items"
                } else {
                    "General"
                }
            });
            ("Pings", target)
        }
        "ally" | "enemy" | "portrait" if !name.starts_with("enemy_gets_") => (
            "Hero interactions",
            partner(name, hero).unwrap_or("General"),
        ),
        "select" | "unselect" | "hero" => ("Hero selection", ""),
        "effort" | "efforts" | "dash" => ("Effort", ""),
        "pain" | "respawn" => ("Pain & death", ""),
        "angry" | "happy" | "sad" | "concerned" | "sleepy" | "howl" | "snarl" => ("Reactions", ""),
        _ if name.contains("_kill_") || name == "revenge_kill" => ("Kills", "General"),
        _ => {
            // Deadlock uses power1..power4 in speech files, in the hero's ability slot order.
            if let Some(slot) = name
                .split('_')
                .find_map(|w| w.strip_prefix("power")?.parse::<usize>().ok())
                && (1..=4).contains(&slot)
                && let Some(ability) = ABILITIES.get(hero).and_then(|a| a.get(slot - 1))
            {
                ("Abilities", ability.name)
            } else if name.starts_with("bespoke_ability") {
                ("Abilities", "General")
            } else if name.starts_with("use_") {
                ("Items", "")
            } else if let Some(other) = partner(name, hero) {
                ("Hero interactions", other)
            } else {
                ("General", "")
            }
        }
    }
}

fn material(name: &str) -> &'static str {
    match first(name.trim_start_matches("bullet_impact_")) {
        "cardboard" => "Cardboard",
        "concrete" => "Concrete",
        "dirt" => "Dirt",
        "flesh" => "Flesh",
        "foliage" | "grass" => "Foliage",
        "glass" => "Glass",
        "metal" | "metalskin" => "Metal",
        "mud" => "Mud",
        "plastic" => "Plastic",
        "pottery" => "Pottery",
        "rubber" => "Rubber",
        "sand" => "Sand",
        "shield" | "hit" => "Shields",
        "tile" => "Tile",
        "urn" => "Soul Urn",
        "water" | "underwater" => "Water",
        "wood" => "Wood",
        _ => "General",
    }
}

pub(super) fn classify(group: &str, hero: &str, folder: &str, name: &str) -> Topic {
    let mut dirs = folder.trim_start_matches("sounds/").split('/');
    let root = dirs.next().unwrap_or_default();
    let sub = dirs.next().unwrap_or_default();
    let child = dirs.next().unwrap_or_default();
    let topic = match group {
        "Voice lines" if !hero.is_empty() => return voice(hero, name),
        "Voice lines" => match sub {
            "shopkeeper" => "Shopkeeper",
            "spirit_jar" => "Soul Urn",
            "newscaster" => "Newscaster",
            "neutral_gremlin" => "Gremlins",
            "seasonal" => "Seasonal",
            "wrecker" => "Wrecker",
            _ => "General",
        },
        "World" => match sub {
            "bullet_impacts" => return ("Bullet impacts", material(name)),
            "breakables" => {
                return (
                    "Breakables",
                    match child {
                        "candy_cauldron" => "Candy cauldrons",
                        "glass" => "Glass",
                        "pottery" => "Pottery",
                        "present" => "Presents",
                        "pumpkin" => "Pumpkins",
                        "tough_crate" => "Reinforced crates",
                        "troll" => "Trolls",
                        "turkey_crate" => "Turkey crates",
                        "wood" => "Wood",
                        _ => "General",
                    },
                );
            }
            "basketball" => "Basketball",
            "urn" => "Soul Urn",
            "zipline" => "Ziplines",
            "teleport" => "Teleporters",
            "vault" => "Sinner's Sacrifice",
            "soul_dealer" => "Soul dealer",
            "koth" => "King of the Hill",
            "powerup" => "Power-ups",
            _ if root == "environmental_hazard" => "Hazards",
            _ => "General",
        },
        "NPCs" => match sub {
            "neutrals" => {
                return (
                    "Neutral camps",
                    match child {
                        "gargoyle" => "Gargoyles",
                        "sushi_bot" => "Sushi bots",
                        "gutter_ghoul" => "Gutter ghouls",
                        "vaults" => "Sinner's Sacrifice",
                        "barbplant" => "Barb plants",
                        "cleaner_bot" => "Cleaner bots",
                        _ => "General",
                    },
                );
            }
            "tier1boss" => "Guardians",
            "tier2boss" => "Walkers",
            "trooper" => "Troopers",
            "patron" => "Patrons",
            "shrine" => "Shrines",
            "watcher" => "Watchers",
            _ => "General",
        },
        "Announcers" => {
            let actor = match child {
                "female_patron" => "Arch Mother",
                "male_patron" => "Hidden King",
                _ => "General",
            };
            return (actor, partner(name, "").unwrap_or("General"));
        }
        "Items" => {
            let track = match sub {
                "weapon" => "Weapon items",
                "tech" => "Spirit items",
                "armor" => "Vitality items",
                _ => "General",
            };
            return (track, ITEMS.get(child).copied().unwrap_or("General"));
        }
        "Movement" => match sub {
            "footsteps" if hero.is_empty() => {
                let surface = name
                    .trim_start_matches("footstep_")
                    .trim_start_matches("hard_")
                    .trim_start_matches("soft_");
                return ("Footsteps", material(surface));
            }
            "footsteps" => "Footsteps",
            "rolljump" => "Rolls & jumps",
            "melee" => "Melee",
            _ => "General",
        },
        "Weapons" => match child {
            "fire" | "tails" => "Firing",
            "reload" => "Reloads",
            "whizby" | "whizbys" => "Passing shots",
            "impact" | "impacts" | "wpn_impact" => "Impacts",
            "zoom" => "Zoom",
            _ if name.contains("reload") => "Reloads",
            _ if name.contains("whizby") => "Passing shots",
            _ if name.contains("impact") => "Impacts",
            _ if name.contains("fire") => "Firing",
            _ => "General",
        },
        "Ambience" => match sub {
            "oneshots" => {
                return (
                    "Locations",
                    match child {
                        "archmother" => "Arch Mother",
                        "hiddenking" => "Hidden King",
                        "green" => "Green lane",
                        "yellow" => "Yellow lane",
                        "blue" => "Blue lane",
                        "chinatown" => "Chinatown",
                        "slums" => "Slums",
                        "exchange" => "Exchange",
                        "birds" => "Birds",
                        _ => "General",
                    },
                );
            }
            "soundscapes" => match child {
                "nature" => "Nature",
                "city_oneshots" => "City",
                "weather" => "Weather",
                "loops" => "Loops",
                _ => "Other soundscapes",
            },
            "hideout" => "Hideout",
            "beds" => "Background sounds",
            _ => "General",
        },
        "Music" => match sub {
            "arpeggiator" => "Hideout bells",
            "brawl" => "Street Brawl",
            "match_intro" => "Match intro",
            "menu" => "Menus",
            _ => match first(name.trim_start_matches("music_")) {
                "menu" | "title" => "Menus",
                "stinger" => "Event cues",
                "hideout" => "Hideout",
                "idol" => "Soul Urn",
                "koth" => "King of the Hill",
                "postgame" => "Postgame",
                _ => "General",
            },
        },
        "Interface" if root == "hit_indicators" => "Hit indicators",
        "Interface" => match first(name.trim_start_matches("ui_")) {
            "shop" | "item" => "Shop",
            "hero" | "herocard" | "heroselection" | "roster" | "draft" => "Hero selection",
            "ranked" | "calibration" => "Ranked",
            "chat" | "friends" | "commend" => "Social",
            "hud" | "lane" | "get" => "HUD",
            "match" | "prematch" | "pause" => "Match",
            "menu" | "keybind" => "Menus",
            _ => "General",
        },
        "Other" => match root {
            "cosmetics" => "Cosmetics",
            "seasonal" => "Seasonal",
            "gameplay" => "Gameplay",
            _ => "General",
        },
        _ => "",
    };
    (topic, "")
}
