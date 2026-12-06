use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const MAX_BYTES: u64 = 64 * 1024;
pub const PARTICLE_LIGHTS: &str = "r_citadel_disable_particle_lights";

// Key, switch label, Balanced value, Performance or community value.
pub type Control = (
    &'static str,
    &'static str,
    Option<&'static str>,
    &'static str,
);
pub const STANDARD: &[Control] = &[
    (
        "r_character_decal_resolution",
        "Reduce character decal resolution",
        Some("512"),
        "256",
    ),
    (
        "lb_barnlight_shadowmap_scale",
        "Reduce spotlight shadow resolution",
        Some("0.75"),
        "0.5",
    ),
    (
        "r_hair_shadowtile",
        "Disable hair self-shadows",
        Some("false"),
        "false",
    ),
    (
        "lb_dynamic_shadow_penumbra",
        "Disable soft shadow edges",
        None,
        "false",
    ),
    (
        "lb_csm_draw_translucent",
        "Disable sun shadows from glass",
        None,
        "false",
    ),
    (
        "lb_csm_draw_alpha_tested",
        "Disable sun shadows from foliage and fences",
        None,
        "false",
    ),
];
pub const COMMUNITY: &[Control] = &[
    (
        "citadel_player_model_force_highest_lod",
        "Allow lower detail on your hero",
        None,
        "false",
    ),
    (
        "r_smooth_morph_normals",
        "Reduce model shading detail",
        None,
        "false",
    ),
    (PARTICLE_LIGHTS, "Reduce particle lighting", None, "true"),
];

#[derive(Clone, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub description: String,
    pub credit: String,
    pub source: String,
    pub settings: BTreeMap<String, String>,
}

impl Entry {
    // Return a compiled constant, never untrusted text for gameinfo.gi.
    pub fn value(&self, &(key, _, first, last): &Control) -> Option<&'static str> {
        let value = self.settings.get(key)?;
        [first, Some(last)]
            .into_iter()
            .flatten()
            .find(|v| value.as_str() == *v)
    }

    pub fn valid(&self) -> bool {
        !self.id.is_empty()
            && self.id.len() <= 48
            && self
                .id
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_')
            && !["off", "balanced", "performance"]
                .iter()
                .any(|s| self.name.eq_ignore_ascii_case(s))
            && [
                (&self.name, 40),
                (&self.description, 300),
                (&self.credit, 160),
            ]
            .iter()
            .all(|(v, max)| {
                !v.is_empty()
                    && v.trim() == v.as_str()
                    && v.len() <= *max
                    && !v.chars().any(char::is_control)
            })
            && matches!(
                self.source.as_str(),
                "https://github.com/Sqooky/OptimizationLock"
                    | "https://github.com/dacooderr/OptiLock"
                    | "https://docs.deadlockmods.app/using-mod-manager/customization#performance-configs"
                    | "https://deadlock.crygup.com/"
            )
            && self.settings.keys().any(|k| k != PARTICLE_LIGHTS)
            && STANDARD
                .iter()
                .chain(COMMUNITY)
                .filter(|s| self.value(s).is_some())
                .count()
                == self.settings.len()
    }
}

pub fn parse(bytes: &[u8]) -> Result<Vec<Entry>, String> {
    if bytes.len() as u64 > MAX_BYTES {
        return Err("Preset catalog exceeds 64 KiB.".into());
    }
    let rows: Vec<Entry> = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    if rows.is_empty() || rows.len() > 32 {
        return Err("Expected 1 to 32 presets.".into());
    }
    for (i, row) in rows.iter().enumerate() {
        if !row.valid()
            || rows[..i].iter().any(|r| {
                r.id == row.id
                    || r.name.eq_ignore_ascii_case(&row.name)
                    || r.settings == row.settings
            })
        {
            return Err(format!("Invalid or duplicate preset at row {}.", i + 1));
        }
    }
    Ok(rows)
}
