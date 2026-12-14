use serde::{Deserialize, Serialize};

pub const MAX_ROWS: usize = 80;
pub const MAX_BYTES: u64 = 1024 * 1024;
pub const MAX_PACKAGE: u64 = 4 * 1024 * 1024;

#[derive(Clone, Deserialize, Serialize)]
pub struct Entry {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
}

impl Entry {
    pub fn valid(&self) -> bool {
        !self.id.is_empty()
            && self.id.len() <= 64
            && self.id.split('_').all(|part| {
                !part.is_empty()
                    && part
                        .bytes()
                        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
            })
            && [
                (&self.name, 120),
                (&self.category, 60),
                (&self.description, 1024),
            ]
            .iter()
            .all(|(text, max)| {
                !text.trim().is_empty() && text.len() <= *max && !text.chars().any(char::is_control)
            })
    }
}

#[derive(Clone, Deserialize, Serialize)]
pub struct Release {
    #[serde(default)]
    pub bytes: Option<u64>,
    pub updated: i64,
    pub sha256: String,
    pub info: Entry,
}
