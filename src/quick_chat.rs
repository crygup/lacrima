use crate::{
    Notice, colors,
    dropdown::Dropdown,
    mod_config::{Manifest, Store},
    text_field,
};
use eframe::egui::{self, Button, RichText, TextEdit, Ui};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

const LIMIT: usize = 8;
const KEYS: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789";

#[derive(Clone, Default, Deserialize, Serialize, PartialEq, Debug)]
pub struct Phrase {
    key: String,
    text: String,
    #[serde(rename = "match")]
    all: bool,
}

#[derive(Deserialize)]
struct Change {
    revision: u64,
    index: usize,
    phrase: Option<Phrase>,
}

fn valid_key(key: &str) -> bool {
    (key.len() == 1 && KEYS.contains(key)) || (1..=12).any(|n| key == format!("F{n}"))
}

fn validate(rows: &[Phrase], index: usize, phrase: &Phrase) -> Result<(), &'static str> {
    if index > rows.len() || index >= LIMIT || !valid_key(&phrase.key) {
        return Err("Choose a letter, number or F1 to F12.");
    }
    if phrase.text.trim().is_empty()
        || phrase.text.encode_utf16().count() > 160
        || phrase.text.chars().any(char::is_control)
    {
        return Err("Enter a message of up to 160 characters.");
    }
    if rows
        .iter()
        .enumerate()
        .any(|(i, p)| i != index && p.key == phrase.key)
    {
        return Err("Another message uses this key.");
    }
    Ok(())
}

pub fn apply(rows: &mut Vec<Phrase>, revision: u64, json: &str) {
    let Ok(Change {
        revision: rev,
        index,
        phrase,
    }) = serde_json::from_str(json)
    else {
        return;
    };
    if rev != revision {
        return;
    }
    if let Some(p) = phrase {
        if validate(rows, index, &p).is_err() {
            return;
        }
        if index == rows.len() {
            rows.push(p)
        } else {
            rows[index] = p
        }
    } else if index < rows.len() {
        rows.remove(index);
    }
}

const CONTROL: [f32; 2] = [100., 34.];

fn user_data() -> Option<PathBuf> {
    let account = crate::invite_launch::active_steam_account()?;
    Some(crate::deadlock::steam_root()?.join(format!("userdata/{account}/1422450")))
}

const PERSONAL: &str = "remote/cfg/citadelkeys_personal.lst";
type Bindings = BTreeMap<String, String>;

// The game stores each action (including hero overrides) in a separate block.
// Quick cast modes also have a numeric "Key", but are not keyboard shortcuts.
fn game_bindings(settings: &str) -> Bindings {
    let mut keys = Bindings::new();
    let mut action = "";
    let mut slots = [("", ""); 2];
    for line in settings.lines().map(str::trim) {
        if line == "}" {
            if !action.contains("CastMode") && !action.is_empty() {
                for (key, modifier) in slots {
                    if !valid_key(key) || !matches!(modifier, "" | "NONE") {
                        continue;
                    }
                    keys.entry(key.to_owned()).or_insert_with(|| {
                        let mut name = String::new();
                        let mut prev = ' ';
                        for c in action.chars().filter(char::is_ascii_alphanumeric) {
                            if (c.is_ascii_uppercase() && prev.is_ascii_lowercase())
                                || (c.is_ascii_digit() && prev.is_ascii_alphabetic())
                            {
                                name.push(' ');
                            }
                            name.push(c);
                            prev = c;
                        }
                        name
                    });
                }
            }
            action = "";
            slots = [("", ""); 2];
        } else if line.starts_with('"') {
            let mut fields = line.split('"').skip(1).step_by(2);
            match (fields.next(), fields.next()) {
                (Some(name), None) => action = name,
                (Some("Key"), Some(k)) => slots[0].0 = k,
                (Some("Key2"), Some(k)) => slots[1].0 = k,
                (Some("Modifier"), Some(m)) => slots[0].1 = m,
                (Some("Modifier2"), Some(m)) => slots[1].1 = m,
                _ => {}
            }
        }
    }
    keys
}

// Never put the contents of a console command in the staged game config.
fn console_bindings(keys: &mut Bindings, settings: &str) {
    for line in settings.lines() {
        let mut fields = line.split_whitespace().map(|s| s.trim_matches('"'));
        let Some(first) = fields.next() else { continue };
        let key = if first.eq_ignore_ascii_case("bind") {
            fields.next().unwrap_or_default()
        } else if line.trim_start().starts_with('"') {
            first
        } else {
            continue;
        };
        let key = key.to_ascii_uppercase();
        if valid_key(&key)
            && fields
                .next()
                .is_some_and(|v| !v.is_empty() && !v.starts_with("//"))
        {
            keys.entry(key)
                .or_insert_with(|| "a console command".into());
        }
    }
}

pub fn bindings(autoexec: &crate::deadlock::Autoexec) -> Option<Bindings> {
    let root = user_data()?;
    let mut keys = game_bindings(&std::fs::read_to_string(root.join(PERSONAL)).ok()?);
    let mut scan = |path| {
        if let Ok(text) = std::fs::read_to_string(path) {
            console_bindings(&mut keys, &text);
        }
    };
    scan(root.join("local/cfg/user_keys_0_slot0.vcfg"));
    if let Some(game) = crate::deadlock::steam_root().and_then(|s| crate::deadlock::detect(&s)) {
        let cfg = game.join("game/citadel/cfg");
        scan(cfg.join("user_keys_default.vcfg"));
        scan(cfg.join("autoexec.cfg"));
    }
    if autoexec.enabled {
        console_bindings(&mut keys, &autoexec.commands);
    }
    Some(keys)
}

fn saved_header(ui: &mut Ui, count: usize, expanded: &mut bool) {
    let w = ui.available_width();
    let icon = ui.id().with("saved arrow");
    let output = Button::new(format!("Saved messages ({count})"))
        .min_size(egui::vec2(w, CONTROL[1]))
        .right_text(egui::Atom::custom(icon, egui::Vec2::splat(16.)))
        .atom_ui(ui);
    if output.response.clicked() {
        *expanded = !*expanded;
    }
    if let Some(rect) = output.rect(icon) {
        let dy = if *expanded { -2. } else { 2. };
        let points =
            [(-4., -dy), (0., dy), (4., -dy)].map(|(x, y)| rect.center() + egui::vec2(x, y));
        ui.painter().add(egui::Shape::line(
            points.to_vec(),
            egui::Stroke::new(1.5_f32, colors(ui).muted),
        ));
    }
}

fn capture(ui: &mut Ui, key: &mut String) {
    let id = ui.id().with("listen");
    let mut listening = ui.data(|d| d.get_temp::<bool>(id).unwrap_or(false));
    let label = if listening {
        "Press a key"
    } else if key.is_empty() {
        "Set key"
    } else {
        key.as_str()
    };
    let button = ui
        .add_sized(CONTROL, Button::new(label).selected(listening))
        .on_hover_text("Choose an unused letter, number or F1 to F12. Esc cancels.");
    if button.clicked() {
        listening = !listening;
        button.request_focus();
    } else if listening {
        if !ui.is_enabled()
            || !button.has_focus()
            || button.clicked_elsewhere()
            || !ui.input(|i| i.focused)
        {
            listening = false;
        } else if let Some(k) = ui.input(|i| {
            i.events.iter().find_map(|e| match e {
                egui::Event::Key {
                    key,
                    pressed: true,
                    repeat: false,
                    modifiers,
                    ..
                } if modifiers.is_none() => Some(*key),
                _ => None,
            })
        }) {
            if valid_key(k.name()) {
                *key = k.name().to_owned();
                listening = false;
            }
            if k == egui::Key::Escape {
                listening = false;
            }
        }
    }
    ui.data_mut(|d| d.insert_temp(id, listening));
}

pub fn editor(
    ui: &mut Ui,
    root: &Path,
    item: &Manifest,
    state: &mut Store,
    autoexec: &crate::deadlock::Autoexec,
    notice: &mut Option<Notice>,
) {
    let id = ui.id().with(("quick chat", item.key()));
    let (saved, mut drafts) = ui
        .data_mut(|d| d.remove_temp::<(Vec<Phrase>, Vec<Phrase>)>(id))
        .unwrap_or_default();
    if saved != state.quick_chat || drafts.is_empty() {
        drafts = state.quick_chat.clone();
        if drafts.len() < LIMIT {
            drafts.push(Phrase::default())
        }
    }
    let count = state.quick_chat.len();
    let cache = id.with(("game controls", autoexec.enabled, &autoexec.commands));
    let mut bindings_cache = ui.data_mut(|d| d.remove_temp::<Option<Bindings>>(cache));
    if ui.input(|i| {
        i.events
            .iter()
            .any(|e| matches!(e, egui::Event::WindowFocused(true)))
    }) {
        bindings_cache = None;
    }
    let open_id = id.with("saved");
    let mut expanded = ui.data(|d| d.get_temp::<bool>(open_id)).unwrap_or(false);
    let mut change = None;
    ui.scope(|ui| {
        let gap = ui.spacing().item_spacing.x;
        let controls = 4. * (CONTROL[0] + gap);
        ui.set_width(ui.available_width().min(390. + controls));
        ui.spacing_mut().interact_size.y = CONTROL[1];
        let mut row = |ui: &mut Ui, index: usize, p: &mut Phrase| {
            let existing = state.quick_chat.get(index);
            ui.push_id((id, existing.map(|s| &s.key)), |ui| {
                let width = ui.available_width();
                // Reserve the Remove column on both rows. Wrap the controls on small windows.
                let field = if width >= controls + 140. {
                    width - controls
                } else {
                    width
                };
                ui.horizontal_wrapped(|ui| {
                    text_field(
                        ui,
                        [field, CONTROL[1]],
                        TextEdit::singleline(&mut p.text)
                            .char_limit(160)
                            .vertical_align(egui::Align::Center)
                            .margin(egui::Margin::symmetric(10, 3))
                            .hint_text(
                                RichText::new("Message to send")
                                    .color(colors(ui).muted.gamma_multiply(0.7)),
                            ),
                    );
                    Dropdown::from_id_salt("channel")
                        .width(CONTROL[0])
                        .selected_text(if p.all { "Match" } else { "Team" })
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut p.all, false, "Team");
                            ui.selectable_value(&mut p.all, true, "Match");
                        });
                    let before = p.key.clone();
                    capture(ui, &mut p.key);
                    if before != p.key {
                        bindings_cache = None;
                    }
                    let valid = validate(&state.quick_chat, index, p);
                    let save = ui.add_enabled(
                        valid.is_ok() && existing != Some(p),
                        Button::new(if existing.is_some() { "Save" } else { "Add" })
                            .min_size(CONTROL.into()),
                    );
                    if save.clicked() {
                        change = Some((index, Some(p.clone())))
                    }
                    if let Err(msg) = valid {
                        save.on_disabled_hover_text(msg);
                    }
                    if existing.is_some() && ui.add_sized(CONTROL, Button::new("Remove")).clicked()
                    {
                        change = Some((index, None))
                    }
                });
                if !p.key.is_empty() {
                    let key = &p.key;
                    if state.quick_chat.iter().enumerate().any(|(i, other)| i != index && other.key == *key) {
                        ui.colored_label(colors(ui).error, format!("{key} is already used by another quick chat message. Choose a different key."));
                    } else if let Some(keys) = bindings_cache.get_or_insert_with(|| bindings(autoexec)) {
                        if let Some(action) = keys.get(key) {
                            ui.colored_label(colors(ui).accent, format!("{key} is also used by {action}. Both actions may run."));
                        }
                    } else {
                        ui.weak("Could not check Deadlock keybinds.");
                    }
                }
            });
        };
        if count < LIMIT {
            row(ui, count, &mut drafts[count]);
        } else {
            ui.weak("All 8 shortcuts are in use. Remove one to add a message.");
        }
        if count > 0 {
            saved_header(ui, count, &mut expanded);
            if expanded {
                for (index, draft) in drafts[..count].iter_mut().enumerate() {
                    row(ui, index, draft);
                }
            }
        }
    });
    if let Some(keys) = bindings_cache {
        ui.data_mut(|d| d.insert_temp(cache, keys));
    }
    ui.data_mut(|d| d.insert_temp(open_id, expanded));
    if let Some((index, phrase)) = change {
        let result = (|| -> crate::vpk::Result<Store> {
            let mut next = Store::for_mod(root, item)?;
            if next.quick_chat != state.quick_chat {
                return Err("Quick chat changed. Reopen Chat Tools.".into());
            }
            if let Some(p) = phrase {
                validate(&next.quick_chat, index, &p)?;
                if index == next.quick_chat.len() {
                    next.quick_chat.push(p);
                } else {
                    next.quick_chat[index] = p;
                }
            } else {
                next.quick_chat.remove(index);
            }
            next.save(root)?;
            Ok(next)
        })();
        match result {
            Ok(next) => {
                if next.quick_chat.len() < count {
                    drafts.remove(index);
                }
                if drafts.len() == next.quick_chat.len() && drafts.len() < LIMIT {
                    drafts.push(Phrase::default());
                }
                *state = next;
                *notice = None;
            }
            Err(e) => *notice = Some(Notice::new(e.to_string(), true)),
        }
    }
    ui.data_mut(|d| d.insert_temp(id, (state.quick_chat.clone(), drafts)));
}

fn chat_key(settings: &str, all: bool) -> Option<(u16, Option<u16>)> {
    let action = if all { "Chat" } else { "ChatTeam" };
    let mut lines = settings.lines().map(str::trim);
    let Some(_) = lines.find(|s| s.trim_matches('"') == action) else {
        return Some((13, all.then_some(16)));
    };
    let mut key = None;
    let mut modifier = None;
    for line in lines.take_while(|s| *s != "}") {
        let mut fields = line.split('"').skip(1).step_by(2);
        match (fields.next(), fields.next()) {
            (Some("Key"), Some(k)) => {
                key = match k {
                    "ENTER" => Some(13),
                    "SPACE" => Some(32),
                    "TAB" => Some(9),
                    _ if valid_key(k) && k.len() == 1 => Some(k.as_bytes()[0] as u16),
                    _ if valid_key(k) => Some(111 + k[1..].parse::<u16>().ok()?),
                    _ => None,
                }
            }
            (Some("Modifier"), Some(m)) => {
                modifier = match m {
                    "SHIFT" => Some(16),
                    "CTRL" | "CONTROL" => Some(17),
                    "ALT" => Some(18),
                    "NONE" => None,
                    _ => return None,
                }
            }
            _ => {}
        }
    }
    Some((key?, modifier))
}

// Only the game UI knows whether the player is typing and which channel opened.
// The helper can request the normal chat shortcut. It never types a phrase.
pub fn run(pid: u32, log: &Path) {
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
    use windows_sys::Win32::{
        Foundation::{CloseHandle, WAIT_TIMEOUT},
        System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
    };
    if crate::deadlock::processes().ok().and_then(|p| p.game) != Some(pid) {
        return;
    }
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        return;
    }
    let path = user_data().map(|dir| dir.join(PERSONAL));
    let mut tail = crate::presence::LogTail::default();
    let mut last = None::<Instant>;
    let mut interval = 250;
    while unsafe { WaitForSingleObject(process, interval) } == WAIT_TIMEOUT {
        let _ = tail.read_lines(log, |line| {
            let Some(message) = line.and_then(crate::presence::panorama_message) else {
                return;
            };
            match message {
                "LACRIMA_QUICK_CHAT_ON" => interval = 30,
                "LACRIMA_QUICK_CHAT_OFF" => interval = 250,
                _ => {}
            }
            let Some(req) = message.strip_prefix("LACRIMA_CHAT_OPEN ") else {
                return;
            };
            let Some((channel, stamp)) = req.split_once(' ') else {
                return;
            };
            let all = match channel {
                "match" => true,
                "team" => false,
                _ => return,
            };
            let Ok(time) = stamp.parse::<u128>() else {
                return;
            };
            let now = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis();
            if now.abs_diff(time) > 400
                || last.is_some_and(|v| v.elapsed() < Duration::from_millis(600))
            {
                return;
            }
            let settings = path
                .as_ref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .unwrap_or_default();
            if let Some((key, modifier)) = chat_key(&settings, all) {
                last = Some(Instant::now());
                let _ = crate::invite_input::open_chat(pid, key, modifier);
            }
        });
    }
    unsafe {
        CloseHandle(process);
    }
}
