use eframe::egui::{self, Ui};

#[derive(Clone, Copy)]
enum Value {
    FrameLimit,
    Decimal(f32, f32),
    Color,
}

impl Value {
    fn accepts(self, text: &str) -> bool {
        match self {
            Self::FrameLimit => text.parse::<u32>().is_ok(),
            Self::Color => text.parse::<u8>().is_ok(),
            Self::Decimal(min, max) => text.parse::<f32>().is_ok_and(|n| (min..=max).contains(&n)),
        }
    }

    fn hint(self) -> String {
        match self {
            Self::FrameLimit => "Enter a whole number of 0 or more.".into(),
            Self::Color => "Enter a whole number from 0 to 255.".into(),
            Self::Decimal(min, max) => format!("Enter a number from {min} to {max}."),
        }
    }
}

// These variables are present in Deadlock's machine and user convar files.
// The values below are editable examples.
const COMMANDS: &[(&str, &str, &str, Value)] = &[
    ("fps_max", "Limit the frame rate during play.", "144", Value::FrameLimit),
    ("fps_max_ui", "Limit the frame rate in the main menu.", "60", Value::FrameLimit),
    ("sensitivity", "Set mouse sensitivity.", "1", Value::Decimal(0.05, 8.0)),
    ("zoom_sensitivity_ratio", "Scale mouse sensitivity while zoomed in.", "1", Value::Decimal(0.03, 3.0)),
    ("volume", "Set the master volume.", "0.8", Value::Decimal(0.0, 1.0)),
    ("snd_gamevolume", "Set the volume of game sounds.", "1", Value::Decimal(0.0, 1.0)),
    ("snd_musicvolume", "Set the music volume.", "0.5", Value::Decimal(0.0, 1.0)),
    ("snd_voipvolume", "Set the incoming voice chat volume.", "1", Value::Decimal(0.0, 2.0)),
    ("citadel_crosshair_color_r", "Set the red part of the crosshair color.", "255", Value::Color),
    ("citadel_crosshair_color_g", "Set the green part of the crosshair color.", "255", Value::Color),
    ("citadel_crosshair_color_b", "Set the blue part of the crosshair color.", "255", Value::Color),
    ("citadel_crosshair_dot_opacity", "Set the opacity of the crosshair dot.", "1", Value::Decimal(0.0, 1.0)),
];

fn has_command(script: &str, name: &str) -> bool {
    for line in script.lines() {
        let mut quoted = false;
        let mut escaped = false;
        let mut start = 0;
        let matches = |s: &str| s.split_ascii_whitespace().next()
            .is_some_and(|token| token.trim_matches('"').eq_ignore_ascii_case(name));
        for (at, c) in line.char_indices() {
            if escaped {
                escaped = false;
            } else if quoted && c == '\\' {
                escaped = true;
            } else if c == '"' {
                quoted = !quoted;
            } else if !quoted && (c == ';' || (c == '/' && line[at..].starts_with("//"))) {
                if matches(&line[start..at]) { return true; }
                if c == '/' { start = line.len(); break; }
                start = at + 1;
            }
        }
        if matches(&line[start..]) { return true; }
    }
    false
}

pub(super) fn show(ui: &mut Ui, id: egui::Id, draft: &mut String) {
    egui::CollapsingHeader::new("Command catalog")
        .id_salt(id.with("catalog"))
        .show(ui, |ui| {
            let key = id.with("catalog value");
            let (mut index, mut value) = ui.data_mut(|d| d.remove_temp::<(usize, String)>(key))
                .unwrap_or_default();
            let controls_width = 200.0;
            let result = ui.horizontal_wrapped(|ui| {
                let previous = index;
                crate::dropdown::Dropdown::from_id_salt(id.with("command"))
                    .selected_text(COMMANDS[index].0)
                    .width((ui.available_width() - controls_width).clamp(100.0, 228.0))
                    .truncate()
                    .show_ui(ui, |ui| {
                        for (i, command) in COMMANDS.iter().enumerate() {
                            ui.selectable_value(&mut index, i, command.0);
                        }
                    });
                if index != previous { value.clear(); }
                let (name, _, example, kind) = COMMANDS[index];
                if ui.available_size_before_wrap().x < controls_width - ui.spacing().item_spacing.x {
                    ui.end_row();
                }
                ui.label("Value");
                let hint = egui::RichText::new(example).color(crate::colors(ui).muted.gamma_multiply(0.55));
                crate::text_field(ui, [84.0, 28.0], egui::TextEdit::singleline(&mut value)
                    .horizontal_align(egui::Align::Center)
                    .vertical_align(egui::Align::Center)
                    .hint_text(hint)
                    .char_limit(32));
                let input = value.trim();
                let valid = kind.accepts(input);
                let command = format!("{name} {input}");
                let newline = !draft.is_empty() && !draft.ends_with('\n');
                let fits = draft.chars().count() + usize::from(newline) + command.len() <= 16_384;
                if ui.add_enabled(valid && fits, egui::Button::new("Add")).clicked() {
                    if newline { draft.push('\n'); }
                    draft.push_str(&command);
                }
                (valid, fits, command)
            });
            let (valid, fits, command) = result.inner;
            let (name, description, _, kind) = COMMANDS[index];
            ui.label(description);
            if valid { ui.monospace(command); }
            if has_command(draft, name) {
                ui.colored_label(crate::colors(ui).accent, "This command already appears in the editor. The last value takes effect.");
            }
            if !value.trim().is_empty() && !valid { ui.weak(kind.hint()); }
            else if !fits { ui.weak("The editor has reached its character limit."); }
            ui.data_mut(|d| d.insert_temp(key, (index, value)));
        });
}
