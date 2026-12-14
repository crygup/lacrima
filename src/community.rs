// Read declarative parts of known Panorama settings. Never run package JavaScript in the manager.
use crate::{
    deadlock::Mod,
    mod_config::{Field, Manifest, Store},
    vpk::{Archive, Result},
};
use serde_json::{Value, json};
use std::{collections::BTreeMap, path::Path};

pub struct Control {
    script: &'static str,
    key: String,
    crc: u32,
    min: f64,
    step: f64,
    factor: f64,
    unit: String,
    boolean: bool,
    pub switch: bool,
    pub steps: usize,
    pub initial: usize,
}

pub fn decimal(x: f64) -> String {
    format!("{x:.6}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}
impl Control {
    fn value(&self, n: usize) -> Value {
        if self.boolean {
            return json!(n == 1);
        }
        if self.key == "warnSecs" && self.steps == 3 {
            return json!([5, 10, 15, 30][n]);
        }
        json!(
            decimal(self.min + self.step * n as f64)
                .parse::<f64>()
                .unwrap()
        )
    }
    pub fn shown(&self, n: usize) -> String {
        format!(
            "{}{}",
            decimal(self.value(n).as_f64().unwrap_or(0.) * self.factor),
            self.unit
        )
    }
}

const LOCK: &str = "core/ql_app";

pub fn widget(ui: &mut eframe::egui::Ui, f: &Field, before: usize) -> usize {
    use eframe::egui::{self, vec2};
    let custom = f.control.as_ref();
    let offset = usize::from(custom.is_some());
    let mut n = before.saturating_sub(offset);
    if let Some(c) = custom {
        if before == 0 {
            if ui
                .button("Override")
                .on_hover_text("Set a value for this profile")
                .clicked()
            {
                return c.initial + 1;
            }
            ui.weak("Use mod setting");
            return 0;
        }
    }
    let on = if custom.is_some_and(|c| c.switch) {
        Some(1)
    } else if f.choices.len() == 2 {
        match (
            f.choices[0].to_lowercase().as_str(),
            f.choices[1].to_lowercase().as_str(),
        ) {
            ("on", "off") | ("yes", "no") | ("enabled", "disabled") | ("true", "false") => Some(0),
            ("off", "on") | ("no", "yes") | ("disabled", "enabled") | ("false", "true") => Some(1),
            _ => None,
        }
    } else {
        None
    };
    let label = |i: usize| {
        if custom.is_some() && !f.choices.is_empty() {
            return f.choices[i].clone();
        }
        custom.map_or_else(
            || {
                format!(
                    "{}{}",
                    f.choices[i],
                    f.spec.get("unit").and_then(Value::as_str).unwrap_or("")
                )
            },
            |c| c.shown(i),
        )
    };
    let count = f.count() - offset;
    let mut dragging = false;
    if let Some(on) = on {
        let (_, rect) = ui.allocate_space(vec2(36., 28.));
        if crate::settings::toggle(ui, rect, &f.label, n == on, vec2(36., 20.)).clicked() {
            n = 1 - n;
        }
        ui.label(if n == on { "On" } else { "Off" });
    } else if custom.is_some_and(|c| c.steps == 0xffffff) {
        let id = ui.id().with("rgb");
        if let Some(v) = ui.data_mut(|d| d.remove_temp::<usize>(id)) {
            n = v;
        }
        let mut rgb = [(n >> 16) as u8, (n >> 8) as u8, n as u8];
        ui.color_edit_button_srgb(&mut rgb);
        n = u32::from_be_bytes([0, rgb[0], rgb[1], rgb[2]]) as usize;
        ui.label(format!("#{n:06X}"));
        dragging = ui.input(|i| i.pointer.primary_down());
        if dragging {
            ui.data_mut(|d| d.insert_temp(id, n));
        }
    } else if custom.is_some_and(|c| c.key != "warnSecs" && f.choices.is_empty())
        || f.spec.get("type").is_some_and(|t| t == "slider")
        || (f.choices.len() > 2
            && f.choices
                .iter()
                .all(|s| s.trim_end_matches('%').parse::<f64>().is_ok()))
    {
        let id = ui.id().with("sliding");
        if let Some(v) = ui.data_mut(|d| d.remove_temp::<usize>(id)) {
            n = v.min(count - 1);
        }
        ui.spacing_mut().slider_width = (ui.available_width() - 176.).clamp(72., 230.);
        let r = ui.add(
            egui::Slider::new(&mut n, 0..=count - 1)
                .integer()
                .show_value(false)
                .smart_aim(false),
        );
        dragging = r.dragged();
        if dragging {
            ui.data_mut(|d| d.insert_temp(id, n));
        }
        ui.label(label(n));
    } else {
        crate::dropdown::Dropdown::from_id_salt(&f.key)
            .selected_text(label(n))
            .show_ui(ui, |ui| {
                for i in 0..count {
                    ui.selectable_value(&mut n, i, label(i));
                }
            });
    }
    if custom.is_some()
        && ui
            .button("Reset")
            .on_hover_text("Use the mod's own setting")
            .clicked()
    {
        return 0;
    }
    if dragging || !ui.is_enabled() {
        before
    } else {
        n + offset
    }
}
const LOCK_MARK: &str = "ConfigAdapter.loadFromFlat(flatConfig, _enableKeyMap);";
const BOOT: &str = "let flatConfig = null;";
const RESET: &str = "for (var k in d) { if (_own(d, k)) { _state[k] = d[k]; } }";
const PATCH: &str = "for (var k in obj) { if (_own(obj, k)) { s[k] = obj[k]; } }";
fn path(script: &str) -> String {
    format!("panorama/scripts/{script}.vjs_c")
}
fn resource(a: &Archive, script: &str) -> Option<(Vec<u8>, String)> {
    let mut b = a.read(a.entries.get(&path(script))?, 1 << 20).ok()?;
    let num = |p: usize| Some(u32::from_le_bytes(b.get(p..p + 4)?.try_into().ok()?) as usize);
    let start = 32 + num(32)?;
    if num(0)? != b.len()
        || num(8)? != 8
        || num(12)? != 2
        || b.get(28..32)? != b"DATA"
        || start < 40
        || start + num(36)? != b.len()
    {
        return None;
    }
    let js = String::from_utf8(b.split_off(start)).ok()?;
    Some((b, js))
}
fn friendly(key: &str) -> String {
    let mut text = key.replace('_', " ").to_lowercase();
    text.get_mut(..1).map(str::make_ascii_uppercase);
    text.replace(" hud", " HUD").replace(" hp", " HP")
}

struct Fields<'a>(&'a mut Vec<Field>, &'static str, u32);
impl Fields<'_> {
    fn add(
        &mut self,
        key: &str,
        label: &str,
        range: [f64; 4],
        factor: f64,
        unit: &str,
        switch: bool,
    ) {
        let [min, max, step, initial] = range;
        let count = (max - min) / step;
        if key.len() > 90
            || key.is_empty()
            || !key.as_bytes()[0].is_ascii_alphabetic()
            || !key.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
            || matches!(key, "constructor" | "prototype")
            || self.0.len() >= 600
            || label.len() > 100
            || unit.len() > 12
            || step < 1e-6
            || !(1e-6..=10000.).contains(&factor)
            || min.abs().max(max.abs()) > 1e8
            || !initial.is_finite()
            || (!(0.999999..=10000.000001).contains(&count)
                && !(self.1 == LOCK && min == 16777216. && max == 33554431. && step == 1.))
            || (count - count.round()).abs() > 1e-6
            || switch && (min != 0. || max != 1. || step != 1.)
        {
            return;
        }
        let steps = count.round() as usize;
        let c = Control {
            script: self.1,
            crc: self.2,
            key: key.into(),
            min,
            step,
            factor,
            unit: unit.into(),
            initial: (((initial - min) / step).round() as usize).min(steps),
            steps,
            switch,
            boolean: switch && self.1 != LOCK,
        };
        // Index zero follows the mod. Changed ranges must not reinterpret old indices.
        let id = format!("{}:{key}:{min}:{step}", self.1);
        if self.0.iter().any(|f| f.key == id) {
            return;
        }
        self.0.push(Field {
            key: id,
            label: label.into(),
            choices: vec![],
            control: Some(c),
            spec: Default::default(),
        });
    }
}

fn lock(f: &mut Fields, schema: &str) -> Option<()> {
    let defaults = schema
        .split_once("var QOL_DEFAULT_CONFIG = {")?
        .1
        .split_once("};")?
        .0;
    let defaults: BTreeMap<_, f64> = defaults
        .lines()
        .filter_map(|line| {
            let (k, v) = line.split_once(':')?;
            Some((k.trim(), v.split(',').next()?.trim().parse().ok()?))
        })
        .collect();
    let body = schema
        .split_once("var QOL_SETTINGS_FIELDS = [")?
        .1
        .split_once("];")?
        .0;
    let normalize_scale = schema.contains("field.max = 300 / field.displayFactor;");
    for line in body.lines() {
        let Ok(e) = serde_json::from_str::<Value>(line.trim().trim_end_matches(',')) else {
            continue;
        };
        let (Some(key), Some(min), Some(max), Some(step)) = (
            e["key"].as_str(),
            e["min"].as_f64(),
            e["max"].as_f64(),
            e["step"].as_f64(),
        ) else {
            continue;
        };
        let Some(&initial) = defaults.get(key) else {
            continue;
        };
        if e["role"] == "legacyAlias" || e["owners"].as_array().is_some_and(Vec::is_empty) {
            continue;
        }
        if e["kind"] == "color" && max == 33554431. {
            f.add(
                key,
                &friendly(key),
                [16777216., max, 1., max],
                1.,
                "",
                false,
            );
            continue;
        }
        let mut options = Vec::new();
        if e["role"] == "enum" {
            if let Some(items) = e["options"].as_array() {
                for pair in items {
                    if pair.get(0).and_then(Value::as_f64)
                        != Some(min + options.len() as f64 * step)
                    {
                        break;
                    }
                    let Some(name) = pair.get(1).and_then(Value::as_str) else {
                        break;
                    };
                    options.push(name.to_owned());
                }
            }
            if options.len() < 2 || min + (options.len() - 1) as f64 * step != max {
                continue;
            }
        }
        if e["kind"] != "number" && e["kind"] != "toggle" {
            continue;
        }
        let factor = e["displayFactor"].as_f64().unwrap_or(1.);
        let (min, max, step) = if matches!(
            e["role"].as_str(),
            Some("scale" | "axisScale" | "fontScale")
        ) && normalize_scale
        {
            (50. / factor, 300. / factor, 1. / factor)
        } else {
            (min, max, step)
        };
        let index = f.0.len();
        f.add(
            key,
            &friendly(key),
            [min, max, step, initial],
            factor,
            e["unit"].as_str().unwrap_or(""),
            e["kind"] == "toggle",
        );
        if let Some(field) = f.0.get_mut(index) {
            field.choices = options;
        }
    }
    Some(())
}

fn prop<'a>(line: &'a str, name: &str) -> Option<&'a str> {
    let v = line.split_once(&format!("{name}:"))?.1.trim_start();
    if let Some(s) = v.strip_prefix('"') {
        Some(s.split_once('"')?.0)
    } else {
        v.split([',', ' ', '\n', '\r', '}']).next()
    }
}

fn map(f: &mut Fields, schema: &str) -> Option<()> {
    let limits = schema.split_once("var LIMITS = {")?.1.split_once("};")?.0;
    let list = schema.split_once("var SETTINGS = [")?.1.split_once("];")?.0;
    let number = |s: &str| -> Option<f64> {
        s.strip_prefix("LIMITS.")
            .map_or(Some(s), |k| prop(limits, k))?
            .parse()
            .ok()
    };
    for row in list.split("{ key: ").skip(1) {
        let (Some(key), Some(label), Some(def)) =
            (row.split('"').nth(1), prop(row, "label"), prop(row, "def"))
        else {
            continue;
        };
        match prop(row, "type") {
            Some("toggle") => f.add(
                key,
                label,
                [0., 1., 1., if def == "true" { 1. } else { 0. }],
                1.,
                "",
                true,
            ),
            Some("slider") => {
                let n = |k| prop(row, k).and_then(number);
                if let (Some(a), Some(b), Some(c), Some(scale), Some(val)) =
                    (n("min"), n("max"), n("step"), n("scale"), number(def))
                {
                    f.add(
                        key,
                        label,
                        [a / scale, b / scale, c / scale, val],
                        scale,
                        prop(row, "unit").unwrap_or(""),
                        false,
                    );
                }
            }
            _ => (),
        }
    }
    for row in list.split("_icon(").skip(1) {
        let mut parts = row.split('"');
        if let (Some(key), Some(label)) = (parts.nth(1), parts.nth(1)) {
            f.add(
                key,
                label,
                [
                    number("LIMITS.iconScaleMinPct")?,
                    number("LIMITS.iconScaleMaxPct")?,
                    number("LIMITS.iconScaleStepPct")?,
                    100.,
                ],
                1.,
                "%",
                false,
            );
        }
    }
    Some(())
}
fn config_var(js: &str) -> Option<&str> {
    let name = js
        .lines()
        .find_map(|l| l.trim().strip_prefix("var ")?.strip_suffix(" = {"))?;
    (name.ends_with("Config") && name.bytes().all(|b| b.is_ascii_alphabetic())).then_some(name)
}
fn notifications(f: &mut Fields, js: &str) {
    for (key, label) in [
        ("enabled", "Enable notifications"),
        ("showSpawn", "Notify on spawn"),
        ("showWarning", "Notify before spawn"),
        ("soundEnabled", "Notification sound"),
    ] {
        if let Some(def @ ("true" | "false")) = prop(js, key) {
            f.add(
                key,
                label,
                [0., 1., 1., if def == "true" { 1. } else { 0. }],
                1.,
                "",
                true,
            );
        }
    }
    if prop(js, "warnSecs") == Some("15") {
        f.add(
            "warnSecs",
            "Warning time",
            [0., 3., 1., 2.],
            1.,
            " s",
            false,
        );
    }
}

pub fn manifest(index: &Path, item: &Mod) -> Result<Option<Manifest>> {
    let a = Archive::open(index)?;
    let mut fields = vec![];
    for (script, schema) in [
        (LOCK, "ql_shared_presets"),
        ("bettermap_state", "bettermap_schema"),
        ("qollite_map_state", "qollite_map_schema"),
        ("notif_config", ""),
        ("qollite_notifications_config", ""),
    ] {
        let Some((_, js)) = resource(&a, script) else {
            continue;
        };
        let mut f = Fields(&mut fields, script, a.entries[&path(script)].crc);
        if schema.is_empty() {
            if config_var(&js).is_some() {
                notifications(&mut f, &js)
            }
        } else if let Some((_, spec)) = resource(&a, schema) {
            if script == LOCK
                && js.matches(LOCK_MARK).count() == 2
                && js.matches(BOOT).count() == 1
                && js.contains("const best = _readBestConfig(hud);")
            {
                lock(&mut f, &spec);
            } else if js.matches(RESET).count() == 1 && js.matches(PATCH).count() == 1 {
                map(&mut f, &spec);
            }
        }
    }
    let umm = a.entries.contains_key(&path("umm_core"));
    if fields.is_empty() && !umm {
        return Ok(None);
    }
    Ok(Some(Manifest {
        quick_chat: false,
        mod_index: 0,
        scope: item.folder.clone(),
        id: format!("community:{}", item.folder),
        name: item.name.clone(),
        fields,
    }))
}

// Replace only the runtime link, at the same load priority. Never write through a hard link.
pub fn stage(addons: &Path, m: &Manifest, state: &Store) -> Result<()> {
    let target = addons.join(format!("pak{:02}_dir.vpk", m.mod_index + crate::deadlock::FIRST_MOD));
    let a = Archive::open(&target)?;
    let mut scripts = BTreeMap::<_, BTreeMap<_, _>>::new();
    for f in &m.fields {
        if let Some(n) = state.choice(m.key(), f).checked_sub(1) {
            let c = f.control.as_ref().unwrap();
            scripts
                .entry((c.script, c.crc))
                .or_default()
                .insert(&c.key, c.value(n));
        }
    }
    let mut changes = BTreeMap::new();
    for ((script, crc), values) in scripts {
        let (mut header, js) = resource(&a, script).ok_or("Missing settings script.")?;
        if a.entries[&path(script)].crc != crc {
            return Err(format!(
                "{} settings changed. Reset its overrides before launching.",
                m.name
            )
            .into());
        }
        let values = serde_json::to_string(&values)?;
        let output = if script == LOCK {
            js.replace(BOOT,&format!("{BOOT}\n if (!best.raw && ConfigAdapter) {{ flatConfig = QOL.buildDefaultConfig(); {LOCK_MARK} }}"))
                .replace(LOCK_MARK, &format!("Object.assign(flatConfig, {values});\n {LOCK_MARK}"))
        } else if script.ends_with("_state") {
            js.replace(
                RESET,
                &format!("{RESET}\n Object.assign(_state, {values});"),
            )
            .replace(PATCH, &format!("{PATCH}\n Object.assign(s, {values});"))
        } else {
            let name = config_var(&js).ok_or("Unknown settings format.")?;
            format!(
                "{js}\n;(function(v){{Object.keys(v).forEach(function(k){{Object.defineProperty({name},k,{{enumerable:true,configurable:true,get:function(){{return v[k]}},set:function(){{}}}});}});}})({values});\n"
            )
        };
        header[36..40].copy_from_slice(&(output.len() as u32).to_le_bytes());
        header.extend(output.as_bytes());
        let len = header.len() as u32;
        header[..4].copy_from_slice(&len.to_le_bytes());
        changes.insert(path(script), header);
    }
    let dir = tempfile::tempdir_in(addons)?;
    let copy = dir.path().join("pak_dir.vpk");
    a.patched_copy(&copy, &changes)?;
    std::fs::rename(copy, target)?;
    Ok(())
}
