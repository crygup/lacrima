use crate::{Library, Palette, cloud::Theme, default_colors};
use eframe::egui::{self, Color32, Context, ThemePreference};

impl Library {
    pub fn appearance(&self) -> Theme {
        match self.theme {
            ThemePreference::System => Theme::System,
            ThemePreference::Light => Theme::Light,
            ThemePreference::Dark => self.tint.filter(|t| t.custom()).unwrap_or(Theme::Dark),
        }
    }

    pub fn set_appearance(&mut self, theme: Theme) {
        self.theme = match theme {
            Theme::System => ThemePreference::System,
            Theme::Light => ThemePreference::Light,
            _ => ThemePreference::Dark,
        };
        self.tint = theme.custom().then_some(theme);
    }
}

impl Theme {
    pub const ALL: [Self; 7] = [
        Self::System,
        Self::Dark,
        Self::Light,
        Self::Blue,
        Self::Pink,
        Self::Orange,
        Self::UltraDark,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System Default",
            Self::Dark => "Dark",
            Self::Light => "Light",
            Self::Blue => "Blue",
            Self::Pink => "Pink",
            Self::Orange => "Orange",
            Self::UltraDark => "Ultra Dark",
        }
    }

    fn dark_colors(self) -> Palette {
        let swatches = match self {
            Self::Blue => [
                0x111c30, 0x0b1323, 0x192841, 0x2b4160, 0x364b68, 0xeff5ff, 0xaebfd9, 0x89c9ff,
                0x38587c, 0x243d5e, 0x2b4a6e,
            ],
            Self::Pink => [
                0x251825, 0x1b111d, 0x312131, 0x503447, 0x55394e, 0xfff2f6, 0xcfafc8, 0xffaad0,
                0x6e445d, 0x46243c, 0x57324a,
            ],
            Self::Orange => [
                0x231913, 0x19120f, 0x30221c, 0x4b362d, 0x564034, 0xfff0df, 0xd4b39d, 0xffa565,
                0x66432e, 0x432819, 0x553524,
            ],
            Self::UltraDark => [
                0x08080a, 0x000000, 0x121214, 0x232327, 0x313136, 0xf7f2e9, 0xb4b2b7, 0xe8bd7d,
                0x383639, 0x242225, 0x2e2c30,
            ],
            _ => return default_colors(true),
        };
        let [
            base,
            side,
            panel,
            control,
            line,
            text,
            muted,
            accent,
            hover,
            pressed,
            selected,
        ] = swatches
            .map(|hex: u32| Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8));
        Palette {
            base,
            side,
            panel,
            control,
            line,
            text,
            muted,
            accent,
            hover,
            pressed,
            selected,
            primary: accent,
            ..default_colors(true)
        }
    }
}

pub fn apply(ctx: &Context, library: &Library) {
    let dark = library.appearance().dark_colors();
    ctx.data_mut(|d| d.insert_temp(egui::Id::new("dark palette"), dark));
    crate::style(ctx, dark);
    ctx.set_theme(library.theme);
}
