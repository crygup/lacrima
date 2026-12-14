use super::{STEAM_BASE, account, egui, run, take};
use std::{collections::VecDeque, sync::mpsc::Receiver};

#[derive(Default)]
pub(super) struct Avatar {
    target: Option<u32>,
    pending: Option<Receiver<super::Result<Option<egui::ColorImage>>>>,
    image: Option<egui::TextureHandle>,
}

#[derive(Default)]
pub(super) struct PlayerNames {
    entries: VecDeque<(u32, Option<String>)>,
    pending: Option<Receiver<super::Result<(u32, Option<String>)>>>,
}

impl PlayerNames {
    pub(super) fn resolve(&mut self, ctx: &egui::Context, id: u32) -> Option<&str> {
        if let Some(Ok(entry)) = take(&mut self.pending) {
            if self.entries.len() == 128 {
                self.entries.pop_front();
            }
            self.entries.push_back(entry);
        }
        if let Some((_, name)) = self.entries.iter().find(|(account, _)| *account == id) {
            return name.as_deref();
        }
        if self.pending.is_none() && id != 0 {
            self.pending = Some(run(ctx, move || {
                Ok((id, account::lookup_name(STEAM_BASE + u64::from(id))))
            }));
        }
        None
    }
}

impl Avatar {
    pub(super) fn texture(
        &mut self,
        ctx: &egui::Context,
        target: u32,
        url: Option<&str>,
    ) -> Option<&egui::TextureHandle> {
        if self.target != Some(target) {
            let url = url.map(str::to_owned);
            self.target = Some(target);
            self.image = None;
            self.pending = Some(run(ctx, move || {
                Ok(account::lookup_avatar(
                    STEAM_BASE + u64::from(target),
                    url.as_deref(),
                ))
            }));
        }
        if let Some(Ok(Some(image))) = take(&mut self.pending) {
            self.image = Some(ctx.load_texture(
                format!("Steam avatar {target}"),
                image,
                egui::TextureOptions::LINEAR,
            ));
        }
        self.image.as_ref()
    }
}
