use crate::{Library, cloud::Theme};
use eframe::egui::{Context, ThemePreference};

impl Library {
    pub fn appearance(&self) -> Theme {
        match self.theme {
            ThemePreference::System => Theme::System,
            ThemePreference::Light => Theme::Light,
            ThemePreference::Dark => Theme::Dark,
        }
    }

    pub fn set_appearance(&mut self, theme: Theme) {
        self.theme = match theme {
            Theme::System => ThemePreference::System,
            Theme::Light => ThemePreference::Light,
            _ => ThemePreference::Dark,
        };
    }
}

impl Theme {
    pub const ALL: [Self; 3] = [Self::System, Self::Dark, Self::Light];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            _ => "Dark",
        }
    }
}

pub fn apply(ctx: &Context, library: &Library) {
    crate::style(ctx);
    ctx.set_theme(library.theme);
}
