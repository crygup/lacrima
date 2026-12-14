use crate::{App, Page, colors, deadlock::Autoexec, online, vpk::Result};
use eframe::egui::{self, Context, Vec2, ViewportCommand, vec2};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File},
    io::{self, Read, Seek, SeekFrom},
    os::windows::ffi::OsStrExt,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};
use tempfile::TempPath;
use windows_sys::Win32::Storage::FileSystem::ReplaceFileW;

const FEED: &str = "https://lacrima.crygup.com/downloads/latest.json";
const EXE: &str = "https://lacrima.crygup.com/downloads/windows";
const GITHUB: &str = "https://api.github.com/repos/crygup/lacrima/releases/latest";
// Reused release tags cannot distinguish older builds. Never reinstall these.
const SUPERSEDED: &[&str] = &[
    "sha256:f6c57a2f72393044e9b572f4e8ff0112a437ca0db9a29dd3fa74bacbc2a11bf0",
    "sha256:943251fefc681d00d9581b4695fe3b734e1190a166fef1c6b669f91df9d6ed51",
];

#[derive(Clone, Deserialize, PartialEq)]
struct Asset {
    id: u64,
    size: u64,
    digest: String,
}

fn json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T> {
    let out = online::curl(url, 2 << 20, 30, &[]).output()?;
    if !out.status.success() {
        return Err("Could not check the latest lacrima release. Try again later.".into());
    }
    Ok(serde_json::from_slice(&out.stdout)?)
}

fn digest(file: &mut File) -> Result<String> {
    let mut sha = Sha256::new();
    file.rewind()?;
    io::copy(file, &mut sha)?;
    Ok(format!("sha256:{:x}", sha.finalize()))
}

fn check() -> Result<Option<Asset>> {
    let asset: Asset = json(FEED)?;
    if !(64..=512 << 20).contains(&asset.size)
        || !asset
            .digest
            .strip_prefix("sha256:")
            .is_some_and(|s| s.len() == 64 && s.bytes().all(|c| c.is_ascii_hexdigit()))
    {
        return Err("Invalid lacrima release details.".into());
    }
    if SUPERSEDED.contains(&asset.digest.as_str())
        || digest(&mut File::open(env::current_exe()?)?)? == asset.digest
    {
        return Ok(None);
    }
    Ok(Some(asset))
}

struct Package {
    asset: Asset,
    path: TempPath,
}

fn download(asset: Asset) -> Result<Package> {
    // The mirror supplies the EXE. Require an independent match from the official release.
    let release: serde_json::Value = json(GITHUB)?;
    let published = release["assets"]
        .as_array()
        .and_then(|list| {
            list.iter()
                .find(|a| a["name"] == "lacrima.exe" && a["state"] == "uploaded")
        })
        .ok_or("GitHub has no published lacrima.exe. Try again later.")?;
    if asset != serde_json::from_value::<Asset>(published.clone())? {
        return Err(
            "The download and GitHub release differ. Check for updates again in a few minutes."
                .into(),
        );
    }

    let exe = env::current_exe()?;
    let file = tempfile::Builder::new()
        .prefix(".lacrima-")
        .tempfile_in(exe.parent().unwrap())
        .map_err(|e| format!("Cannot write to the lacrima folder. {e}"))?;
    let result = online::curl(EXE, asset.size, 300, &[])
        .stdout(file.reopen()?)
        .status()?;
    if !result.success() {
        return Err("Could not download the update. Click the download icon to retry.".into());
    }
    file.as_file().sync_all()?;
    Ok(Package {
        asset,
        path: file.into_temp_path(),
    })
}

pub(super) struct Reload {
    exe: PathBuf,
    backup: PathBuf,
    page: Page,
}

impl Package {
    fn install(self, page: Page) -> Result<Reload> {
        // Verify just before installation, including after waiting for unsaved edits.
        let mut file = File::open(&self.path)?;
        if file.metadata()?.len() != self.asset.size || digest(&mut file)? != self.asset.digest {
            return Err("Update checksum failed. Your copy of lacrima has not changed.".into());
        }
        let mut dos = [0; 64];
        file.rewind()?;
        file.read_exact(&mut dos)?;
        let offset = u32::from_le_bytes(dos[60..64].try_into().unwrap());
        file.seek(SeekFrom::Start(offset.into()))?;
        let mut pe = [0; 6];
        file.read_exact(&mut pe)?;
        if &dos[..2] != b"MZ" || &pe != b"PE\0\0\x64\x86" {
            return Err("The update is not a 64-bit Windows app.".into());
        }
        crate::install::verify_update(&self.path)?;
        drop(file);

        let exe = env::current_exe()?;
        let backup = exe.with_extension("exe.previous");
        let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<_>>();
        let ok = unsafe {
            ReplaceFileW(
                wide(&exe).as_ptr(),
                wide(&self.path).as_ptr(),
                wide(&backup).as_ptr(),
                0,
                std::ptr::null(),
                std::ptr::null(),
            )
        };
        if ok == 0 {
            let error = io::Error::last_os_error();
            if !exe.try_exists()? && backup.try_exists()? {
                fs::rename(&backup, &exe)?;
            }
            return Err(format!("Could not replace lacrima.exe. {error}").into());
        }
        Ok(Reload { exe, backup, page })
    }
}

impl Reload {
    // eframe saved the window and released the library lock before we get here.
    pub fn reopen(self) {
        if let Err(error) = Command::new(&self.exe)
            .arg("--updated")
            .arg(self.page.title())
            .spawn()
        {
            let message = match fs::rename(&self.backup, &self.exe) {
                Ok(()) => "The previous EXE was restored. Open lacrima again.".to_owned(),
                Err(_) => format!("The previous EXE is at {}.", self.backup.display()),
            };
            rfd::MessageDialog::new()
                .set_title("lacrima update")
                .set_description(format!("Could not reopen lacrima. {error}\n{message}"))
                .set_level(rfd::MessageLevel::Error)
                .show();
        }
    }
}

enum Reply {
    Checked(Option<Asset>),
    Downloaded(Package),
}

pub(super) struct Updater {
    restart: mpsc::Sender<Reload>,
    checked: Option<Instant>,
    available: Option<Asset>,
    job: Option<mpsc::Receiver<Result<Reply>>>,
    ready: Option<Package>,
    automatic: bool,
    message: Option<crate::Notice>,
}

impl Updater {
    pub fn new(restart: mpsc::Sender<Reload>) -> Self {
        Self {
            restart,
            checked: None,
            available: None,
            job: None,
            ready: None,
            automatic: false,
            message: None,
        }
    }

    pub fn show_status(&mut self, ui: &mut egui::Ui) -> bool {
        self.message.as_mut().is_some_and(|message| message.show(ui))
    }

    pub fn can_check(&self) -> bool {
        self.job.is_none() && self.ready.is_none()
    }

    fn start(&mut self, ctx: &Context, job: impl FnOnce() -> Result<Reply> + Send + 'static) {
        let (send, rx) = mpsc::channel();
        self.job = Some(rx);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = send.send(job());
            ctx.request_repaint();
        });
    }

    pub fn check(&mut self, ctx: &Context, manual: bool) {
        self.checked = Some(Instant::now());
        self.message = manual.then(|| crate::Notice::new("Checking for app updates…".into(), false));
        self.start(ctx, || check().map(Reply::Checked));
    }

    fn fetch(&mut self, ctx: &Context, automatic: bool) {
        let Some(asset) = self.available.clone() else {
            return;
        };
        self.automatic = automatic;
        self.message = Some(crate::Notice::new("Downloading lacrima update…".into(), false));
        self.start(ctx, move || download(asset).map(Reply::Downloaded));
    }
}

impl App {
    pub(super) fn restore_updated_page(&mut self) {
        if env::args_os().nth(1).as_deref() != Some("--updated".as_ref()) {
            return;
        }
        use Page::*;
        let name = env::args_os().nth(2).unwrap_or_default();
        self.page = [
            InstalledMods,
            OnlineMods,
            Wardrobe,
            Settings,
            ConfigEditor,
            SoundEditor,
            PlayerLookup,
            Autoexec,
            Help,
        ]
        .into_iter()
        .find(|p| name == p.title())
        .unwrap_or(InstalledMods);
        self.notice = Some(crate::Notice::new("Updated lacrima.".into(), false));

        if self.page == ConfigEditor {
            self.load_config_mods();
        }
    }

    pub(super) fn app_update_button(&mut self, ui: &mut egui::Ui) {
        let u = &mut self.app_update;
        if u.available.is_none() {
            return;
        }
        if u.job.is_some() || u.ready.is_some() {
            ui.spinner();
            return;
        }
        let p = colors(ui);
        let (rect, response) = ui.allocate_exact_size(Vec2::new(32., 27.), egui::Sense::click());
        let hover = response.hovered() || response.has_focus();
        let bg = if hover { p.hover } else { p.side };
        let pen = egui::Stroke::new(1.7_f32, if hover { p.accent } else { p.text });
        let paint = ui.painter();
        paint.rect_filled(rect, 4, bg);
        let c = rect.center() - vec2(1., 0.);
        paint.line_segment([c + vec2(0., -7.), c + vec2(0., 3.)], pen);
        paint.line(
            vec![c + vec2(-4., -1.), c + vec2(0., 3.), c + vec2(4., -1.)],
            pen,
        );
        paint.line(
            vec![
                c + vec2(-7., 3.),
                c + vec2(-7., 7.),
                c + vec2(7., 7.),
                c + vec2(7., 3.),
            ],
            pen,
        );
        paint.circle_filled(c + vec2(8., -6.), 3., p.accent);
        response.widget_info(|| {
            egui::WidgetInfo::labeled(egui::WidgetType::Button, true, "Update available")
        });
        if response
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text("Update available")
            .clicked()
        {
            self.notice = None;
            u.fetch(ui.ctx(), false);
        }
    }

    fn update_wait(&self, ctx: &Context) -> Option<&'static str> {
        if self.sound.dirty() {
            return Some("Finish editing this sound to update.");
        }
        if self.app_update.automatic && self.status.as_ref().is_some_and(|s| s.game.is_some()) {
            return Some("Update ready. Waiting for Deadlock to close.");
        }
        if self.reorder.is_some() {
            return Some("Save or cancel the load order to update.");
        }
        if ctx.data(|d| {
            self.library.profiles.iter().any(|p| {
                d.get_temp::<Autoexec>(egui::Id::new(("autoexec draft", &p.name)))
                    .is_some()
            })
        }) {
            return Some("Save or discard your Autoexec edits to update.");
        }
        if self.work.is_some()
            || self.account.syncing()
            || self.account.open
            || ctx.memory(|m| m.top_modal_layer().is_some())
            || egui::Popup::is_any_open(ctx)
            || ctx
                .memory(|m| m.focused())
                .is_some_and(|id| egui::TextEdit::load_state(ctx, id).is_some())
            || ctx.input(|i| i.pointer.any_down())
        {
            return Some("Update ready. Waiting for you to finish.");
        }
        None
    }

    pub(super) fn poll_app_update(&mut self, ctx: &Context) {
        if ctx.input(|i| i.viewport().close_requested()) {
            return;
        }
        let u = &mut self.app_update;
        if let Some(rx) = &u.job {
            let reply = match rx.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => Err("App update was interrupted.".into()),
                Ok(reply) => reply,
            };
            u.job = None;
            let visible = u.message.take().is_some();
            match reply {
                Ok(Reply::Checked(asset)) => {
                    u.available = asset;
                    if self.library.auto_update_app && u.available.is_some() {
                        u.fetch(ctx, true);
                    } else if visible {
                        self.notice = Some(crate::Notice::new(
                            if u.available.is_some() {
                                "App update available."
                            } else {
                                "No app updates available."
                            }
                            .into(),
                            false,
                        ));

                    }
                }
                Ok(Reply::Downloaded(file)) => u.ready = Some(file),
                Err(e) if visible => self.notice = Some(crate::Notice::new(e.to_string(), true)),
                Err(_) => {} // Offline startup should not interrupt regular use.
            }
            ctx.request_repaint();
        }
        if u.ready.is_some() {
            if u.automatic && !self.library.auto_update_app {
                u.ready = None;
                u.message = None;
                return;
            }
            let waiting = self.update_wait(ctx);
            let u = &mut self.app_update;
            if waiting != u.message.as_ref().map(|notice| notice.text.as_str()) {
                u.message = waiting.map(|text| crate::Notice::new(text.into(), false));
            }
            if u.message.is_some() {
                return;
            }
            match u.ready.take().unwrap().install(self.page) {
                Ok(launch) => {
                    let _ = u.restart.send(launch);
                    u.available = None;
                    u.message = Some(crate::Notice::new("Reopening lacrima…".into(), false));
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
                Err(e) => self.notice = Some(crate::Notice::new(e.to_string(), true)),
            }
        } else if u.can_check()
            && u.checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(3600))
        {
            u.check(ctx, false);
        }
    }
}
