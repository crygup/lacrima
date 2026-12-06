use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[path = "../site/src/presets.rs"]
mod presets;
pub use presets::PARTICLE_LIGHTS;
use presets::{COMMUNITY, Entry, STANDARD};
use std::sync::mpsc::{self, Receiver};

pub struct Catalog {
    pub entries: Vec<Entry>,
    pending: Option<Receiver<Option<Vec<Entry>>>>,
    pub offline: bool,
    pub fetched: bool,
}

impl Default for Catalog {
    fn default() -> Self {
        Self {
            entries: presets::parse(include_bytes!("../site/presets.json"))
                .expect("bundled presets"),
            pending: None,
            offline: false,
            fetched: false,
        }
    }
}

fn hosted() -> Option<Vec<Entry>> {
    let output = crate::online::curl(
        "https://deadlock.crygup.com/assets/presets/catalog.json",
        presets::MAX_BYTES,
        10,
        &[],
    )
    .output()
    .ok()?;
    if !output.status.success() {
        return None;
    }
    presets::parse(&output.stdout).ok()
}

impl Catalog {
    pub fn refresh(&mut self, ctx: &eframe::egui::Context) {
        if self.pending.is_some() {
            return;
        }
        let (send, rx) = mpsc::channel();
        self.pending = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(hosted());
            ctx.request_repaint();
        });
    }

    pub fn update(&mut self) {
        if let Some(rx) = &self.pending {
            match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Ok(Some(entries)) => {
                    self.entries = entries;
                    self.fetched = true;
                    self.offline = false;
                }
                _ => self.offline = true,
            }
            self.pending = None;
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
pub enum Preset {
    #[default]
    Off,
    Balanced,
    Performance,
    Community(Entry),
}

impl Preset {
    pub fn label(&self) -> &str {
        match self {
            Self::Off => "Off",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
            Self::Community(entry) => &entry.name,
        }
    }

    pub fn changes(&self) -> impl Iterator<Item = (&'static str, &'static str, &'static str)> + '_ {
        let extra = if matches!(self, Self::Community(_)) {
            COMMUNITY
        } else {
            &[]
        };
        STANDARD.iter().chain(extra).filter_map(move |control| {
            let &(key, label, balanced, performance) = control;
            let value = match self {
                Self::Off => return None,
                Self::Balanced => balanced?,
                Self::Performance => performance,
                Self::Community(entry) => entry.value(control)?,
            };
            Some((key, label, value))
        })
    }
}

#[derive(Clone, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Graphics {
    pub preset: Preset,
    pub skipped: BTreeSet<String>,
    pub reduce_particle_lighting: bool,
}

impl Graphics {
    pub fn is_default(&self) -> bool {
        self.preset == Preset::Off && self.skipped.is_empty()
    }

    pub fn enabled(&self, key: &str) -> bool {
        if key == PARTICLE_LIGHTS {
            self.reduce_particle_lighting
        } else {
            !self.skipped.contains(key)
        }
    }

    pub fn choose(&mut self, preset: Preset) {
        self.preset = preset;
        self.reduce_particle_lighting = false;
    }

    pub fn toggle(&mut self, key: &str) {
        if key == PARTICLE_LIGHTS {
            self.reduce_particle_lighting = !self.reduce_particle_lighting;
        } else if !self.skipped.remove(key) {
            self.skipped.insert(key.into());
        }
    }

    pub fn apply(&self, config: &mut String) -> crate::vpk::Result<()> {
        if let Preset::Community(entry) = &self.preset
            && !entry.valid()
        {
            return Err("Invalid performance preset. Choose Off or select another preset.".into());
        }
        let changes: Vec<_> = self
            .preset
            .changes()
            .filter(|(key, _, _)| self.enabled(key))
            .collect();
        if changes.is_empty() {
            return Ok(());
        }

        // Require the stock layout and unique keys. Do not replace Valve's
        // values or nested min/max constraints if a later update adds them.
        let error = "Deadlock's graphics configuration changed. Set Performance preset to Off in Settings and launch again.";
        let mut offset = 0;
        let mut depth = 0;
        let mut expect_brace = false;
        let mut insert_at = None;
        for line in config.split_inclusive('\n') {
            offset += line.len();
            let value = line.split("//").next().unwrap_or_default().trim();
            if value.is_empty() {
                continue;
            }
            if expect_brace {
                if value != "{" {
                    return Err(error.into());
                }
                insert_at = Some(offset);
                expect_brace = false;
            }
            let key = value.split_whitespace().next().unwrap().trim_matches('"');
            if key.eq_ignore_ascii_case("ConVars") {
                if depth != 1 || insert_at.is_some() {
                    return Err(error.into());
                }
                expect_brace = true;
            }
            if changes
                .iter()
                .any(|(name, _, _)| key.eq_ignore_ascii_case(name))
            {
                return Err(error.into());
            }
            // Ignore braces inside quoted strings.
            for part in value.split('"').step_by(2) {
                depth += part.matches('{').count() as i32 - part.matches('}').count() as i32;
            }
        }
        let at = insert_at.filter(|_| depth == 0).ok_or(error)?;
        let newline = if config[..at].ends_with("\r\n") {
            "\r\n"
        } else {
            "\n"
        };
        let mut entries = String::new();
        for (key, _, value) in changes {
            entries.push_str(&format!("\t\t\"{key}\" \"{value}\"{newline}"));
        }
        config.insert_str(at, &entries);
        Ok(())
    }
}
