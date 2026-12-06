mod auth;

use crate::{
    App, WorkUpdate,
    cloud::*,
    deadlock::{self, Library},
    mod_config,
    online::{Listing, Origin},
    performance::{Graphics, Preset},
    profile,
};
use eframe::egui::{self, Context, Id};
use std::{
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};
mod identity;
mod sync;
use sync::{Action, Check};

static CHANGES: AtomicU64 = AtomicU64::new(0);
pub fn changed() {
    CHANGES.fetch_add(1, Ordering::Relaxed);
}

impl Link {
    pub fn listing(row: &Listing) -> Self {
        let mut link = Self::new(&row.origin, &row.name, row.safe_for_browse);
        link.author = row
            .author
            .clone()
            .filter(|a| !a.trim().is_empty() && a.len() <= 512 && !a.chars().any(char::is_control));
        link
    }
    fn new(o: &Origin, name: &str, safe_for_browse: bool) -> Self {
        Self {
            site: o.site,
            id: o.id.clone(),
            gamebanana: o.gamebanana,
            name: name.into(),
            author: None,
            safe_for_browse,
        }
    }
    pub fn origin(&self) -> Origin {
        Origin {
            site: self.site,
            id: self.id.clone(),
            gamebanana: self.gamebanana,
            installed_at: None,
            package: None,
        }
    }
}

fn snapshot(root: &Path, l: &Library, ctx: &Context) -> Result<Snapshot, String> {
    let mut profiles = vec![];
    for p in &l.profiles {
        let mut mods = vec![];
        for m in &p.mods {
            let Some(o) = &m.origin else { continue };
            let choices = mod_config::export_choices(root, m)
                .map_err(|e| format!("{}: {e}", m.name))?
                .unwrap_or_default();
            mods.push(Item {
                link: Link::new(o, &m.name, false),
                package: o.package.as_ref().unwrap_or(&m.filename).clone(),
                enabled: m.enabled,
                choices,
            });
        }
        let g = &p.graphics;
        profiles.push(Profile {
            autoexec: Some(p.autoexec.clone()),
            name: p.name.clone(),
            mods,
            preset: match &g.preset {
                Preset::Community(e) => e.id.clone(),
                other => other.label().into(),
            },
            skipped: g.skipped.clone(),
            particles: g.reduce_particle_lighting,
        });
    }
    let grid = |page: &str| {
        ctx.data_mut(|d| {
            d.get_persisted::<bool>(Id::new(("grid view", page)))
                .unwrap_or_default()
        })
    };
    let s = Snapshot {
        rules: l.rules.clone(),
        version: 2,
        profiles,
        active: l.active,
        bookmarks: l.bookmarks.iter().map(Link::listing).collect(),
        bookmark_folders: l.bookmark_folders.clone(),
        folder_styles: l.folder_styles.clone(),
        theme: l.appearance(),
        hide_nsfw: l.hide_nsfw,
        hide_crygup: l.hide_crygup_tab,
        installed_grid: grid("installed"),
        online_grid: grid("online"),
    };
    if !s.valid() {
        return Err("An unsupported name, source, or package prevents saving. Your account copy has not changed.".into());
    }
    Ok(s)
}

enum Reply {
    Login(String),
    Sync(Check),
    Deleted,
}
#[derive(Default, PartialEq)]
enum View {
    #[default]
    Main,
    Review,
    Replace,
    Delete,
}
#[derive(Default)]
pub struct Panel {
    pub open: bool,
    token: String,
    check: Option<Check>,
    pending: Option<mpsc::Receiver<Result<Reply, String>>>,
    cancel: Option<mpsc::Sender<()>>,
    user: Option<identity::Identity>,
    photo_job: Option<mpsc::Receiver<identity::Identity>>,
    seen: u64,
    due: Option<Instant>,
    refresh: Option<Instant>,
    game: bool,
    focused: bool,
    error: String,
    view: View,
    approved: bool,
    attempted: Option<i64>,
}
impl Panel {
    fn sign_in(&mut self, ctx: &Context) {
        let (tx, rx) = mpsc::channel();
        self.open = true;
        self.cancel = Some(tx);
        let browser = ctx.clone();
        self.run(ctx, move |_| auth::sign_in(&browser, rx).map(Reply::Login));
    }

    fn refresh(&mut self) {
        self.user = None;
        self.due = Some(Instant::now());
    }

    pub fn settings(&mut self, ui: &mut egui::Ui) {
        use crate::settings::action_group;
        use egui::{Button, vec2};
        if self.token.is_empty() {
            let mut row = action_group(ui, "Steam", "Sync your profiles, bookmarks and settings.", 160.);
            if row.add_enabled(!self.syncing(), Button::new("Sign in with Steam")
                .min_size(vec2(160., 38.))).clicked() {
                self.sign_in(ui.ctx());
            }
        } else {
            let detail = if self.attention() { self.hint() }
                else if self.syncing() { "Checking for changes…" }
                else { "Signed in with Steam" };
            let mut row = action_group(ui, self.label(), detail, 328.);
            let ready = !self.syncing();
            let can_delete = self.check.as_ref().is_some_and(|c| c.info.backup.data.is_some());
            if row.add_enabled(ready, Button::new("Refresh").min_size(vec2(83., 38.))).clicked() {
                self.refresh();
            }
            if row.add_enabled(ready, Button::new("Sign out").min_size(vec2(83., 38.))).clicked() {
                self.logout();
            }
            if row.add_enabled(ready && can_delete, Button::new("Delete cloud data")
                .min_size(vec2(146., 38.))).on_disabled_hover_text("No cloud data to delete.")
                .clicked() {
                self.open = true;
                self.view = View::Delete;
            }
        }
    }

    pub fn syncing(&self) -> bool {
        self.pending.is_some()
    }

    pub fn load() -> Self {
        Self {
            token: auth::remembered(),
            ..Self::default()
        }
    }
    pub fn label(&self) -> &str {
        if let Some(u) = &self.user {
            &u.name
        } else if self.token.is_empty() {
            "Sign in"
        } else {
            "Steam account"
        }
    }
    pub fn photo(&self) -> Option<egui::TextureId> {
        self.user.as_ref()?.image.as_ref().map(|h| h.id())
    }
    fn paused(&self) -> bool {
        self.check
            .as_ref()
            .is_some_and(|c| c.action != Action::Current)
    }
    pub fn attention(&self) -> bool {
        !self.error.is_empty() || self.paused()
    }
    pub fn hint(&self) -> &str {
        if !self.error.is_empty() {
            &self.error
        } else if self.paused() {
            "Account sync needs your review"
        } else {
            self.label()
        }
    }
    fn run(
        &mut self,
        ctx: &Context,
        job: impl FnOnce(String) -> Result<Reply, String> + Send + 'static,
    ) {
        let ctx = ctx.clone();
        let token = self.token.clone();
        let (tx, rx) = mpsc::channel();
        self.error.clear();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(job(token));
            ctx.request_repaint();
        });
    }
    fn poll(&mut self, ctx: &Context, steam: Option<&Path>) {
        if let Some(rx) = &self.photo_job
            && let Ok(user) = rx.try_recv()
        {
            self.user = Some(user);
            self.photo_job = None;
        }
        let Some(rx) = &self.pending else { return };
        let reply = match rx.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => Err("Account request failed. Try again.".into()),
            Ok(r) => r,
        };
        self.pending = None;
        self.cancel = None;
        self.view = View::Main;
        self.approved = false;
        self.refresh = Some(Instant::now());
        match reply {
            Ok(Reply::Login(token)) => {
                if !auth::remember(&token) {
                    self.error = "Windows could not remember the sign-in.".into();
                }
                self.token = token;
                self.due = Some(Instant::now());
            }
            Ok(Reply::Deleted) => self.logout(),
            Ok(Reply::Sync(check)) => {
                if check.action != Action::Current
                    && !check.automatic
                    && (!self.paused()
                        || self.check.as_ref().is_some_and(|c| {
                            c.action != check.action
                                || c.info.backup.revision != check.info.backup.revision
                        }))
                {
                    self.open = true;
                }
                if self.user.is_none() && self.photo_job.is_none() {
                    let (tx, rx) = mpsc::channel();
                    self.photo_job = Some(rx);
                    let (c, id, steam) = (
                        ctx.clone(),
                        check.info.steam.clone(),
                        steam.map(Path::to_owned),
                    );
                    std::thread::spawn(move || {
                        let _ = tx.send(identity::Identity::load(&c, steam.as_deref(), &id));
                        c.request_repaint();
                    });
                }
                self.check = Some(check);
            }
            Err(e) => {
                if e == auth::EXPIRED {
                    self.logout();
                }
                self.check = None;
                // On a racing write, fetch again without permission to overwrite.
                if e.starts_with("Another device") {
                    self.due = Some(Instant::now());
                }
                self.error = e;
            }
        }
    }
    fn logout(&mut self) {
        let token = std::mem::take(&mut self.token);
        *self = Self {
            open: self.open,
            ..Default::default()
        };
        if !auth::remember("") {
            self.error = "Windows could not remove the saved sign-in.".into();
        }
        if !token.is_empty() {
            std::thread::spawn(move || {
                let _ = auth::request::<bool>("POST", "logout", &token, None);
            });
        }
    }
}

fn summary(ui: &mut egui::Ui, title: &str, profiles: usize, mods: usize, bookmarks: usize) {
    ui.label(title);
    ui.weak(format!(
        "{profiles} profiles  ·  {mods} online mods  ·  {bookmarks} bookmarks"
    ));
}
fn review(ui: &mut egui::Ui, s: &Snapshot, l: &Library, approved: &mut bool) -> bool {
    let mut commands = false;
    ui.label("Use the account profiles and settings here. Missing mods download from their sources. Local mods stay on this device.");
    let h = (ui.ctx().content_rect().height() - 290.).clamp(90., 480.);
    ui.set_max_height(ui.min_rect().height() + h + 100.);
    egui::ScrollArea::vertical().max_height(h).show(ui, |ui| {
        for p in &s.profiles {
            ui.separator();
            ui.strong(&p.name);
            if sync::requires_review(p, l) {
                commands = true;
                let a = p.autoexec.as_ref().unwrap();
                ui.label(if !a.enabled {
                    "Autoexec is off"
                } else if a.vanilla {
                    "Autoexec runs on modded and vanilla launches"
                } else {
                    "Autoexec runs on modded launches"
                });
                ui.add(egui::Label::new(egui::RichText::new(&a.commands).monospace()).wrap());
            }
            for m in &p.mods {
                ui.weak(format!(
                    "{}  ·  {}{}",
                    m.link.name,
                    m.link.site.label(),
                    if m.enabled { "" } else { "  ·  Disabled" }
                ));
            }
        }
    });
    if commands {
        ui.checkbox(approved, "I reviewed and trust these Autoexec commands.");
    }
    !commands || *approved
}

impl App {
    pub fn open_account(&mut self, _ctx: &Context) {
        self.account.open = true;
    }
    fn synchronize(&mut self, ctx: &Context, confirm: Option<i64>) {
        let p = &mut self.account;
        let unchanged = if p.due.is_none() && !p.paused() {
            p.check.as_ref().map(|c| c.info.backup.revision)
        } else {
            None
        };
        p.due = None;
        let (root, l, c) = (self.root.clone(), self.library.clone(), ctx.clone());
        p.run(ctx, move |token| {
            sync::sync(&root, &l, &c, &token, unchanged, confirm).map(Reply::Sync)
        });
    }
    pub fn account_view(&mut self, ctx: &Context, busy: bool) {
        let p = &mut self.account;
        p.poll(ctx, self.steam.as_deref());
        let game = self.status.as_ref().is_some_and(|x| x.game.is_some());
        let now = Instant::now();
        let seen = CHANGES.load(Ordering::Relaxed);
        if seen != p.seen || p.game && !game {
            p.seen = seen;
            p.due = Some(now + Duration::from_millis(850));
        }
        p.game = game;
        let focus = ctx.input(|i| i.focused);
        let refresh = p.refresh.is_none_or(|t| {
            focus && t.elapsed() >= Duration::from_secs(if p.focused { 120 } else { 10 })
        });
        p.focused = focus;
        if !p.token.is_empty()
            && !busy
            && p.pending.is_none()
            && p.view == View::Main
            && p.due.map_or(refresh && !p.paused(), |t| now >= t)
        {
            self.synchronize(ctx, None);
        }
        let p = &mut self.account;
        let incoming = p
            .check
            .as_ref()
            .filter(|x| x.automatic && p.attempted != Some(x.info.backup.revision));
        if let Some(check) = incoming
            && !busy
            && !game
            && p.due.is_none()
            && p.pending.is_none()
            && self.reorder.is_none()
            && self.install_choices.is_none()
            && !self.sound.dirty()
            && !matches!(self.page, crate::Page::ConfigEditor | crate::Page::Autoexec)
            && p.view == View::Main
            && (p.open || ctx.memory(|m| m.top_modal_layer().is_none()))
        {
            let info = check.info.clone();
            self.apply_account(ctx, info, false);
            return;
        }
        if !p.open {
            return;
        }
        let mut apply = None;
        let mut overwrite = None;
        let modal=crate::profile_modal(ctx,"steam account").show(ctx,|ui|{
            crate::profile_modal_size(ui);
            ui.horizontal(|ui|{
                if let Some(photo)=p.photo(){ui.add(egui::Image::new((photo,egui::Vec2::splat(42.))).corner_radius(21));}
                ui.allocate_ui_with_layout(egui::vec2(ui.available_width()-50.,34.),egui::Layout::left_to_right(egui::Align::Center),|ui|{
                    ui.add(egui::Label::new(egui::RichText::new(if p.token.is_empty(){"Steam account"}else{p.label()}).heading()).truncate());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center),|ui|{
                    if ui.button("×").on_hover_text("Close").clicked(){p.open=false;}
                });
            });
            if p.pending.is_some(){
                ui.horizontal(|ui|{ui.spinner();ui.label(if p.cancel.is_some(){"Finish signing in on Steam in your browser."}else{"Syncing your account"});});
                return
            }
            if !p.error.is_empty(){ui.label(&p.error);}
            if p.token.is_empty(){
                ui.label("Sign in to sync profiles, online mods, bookmarks, settings and Autoexec.");
                if ui.add(crate::ui_button(ui,"Sign in with Steam")).clicked(){
                    p.sign_in(ctx);
                }
                return
            }
            let mut can_delete=false;
            if let Some(check)=&p.check{
                let info=&check.info;
                let revision=info.backup.revision;
                let data=info.backup.data.as_ref();
                can_delete=data.is_some();
                match p.view {
                    View::Main=>{
                        if check.action!=Action::Current{
                            ui.label(match check.action{
                                Action::Conflict=>"Both devices changed. Sync is paused. Which copy do you want to keep?",
                                Action::Incoming=>"Your account has changes from another device. Review them before applying.",
                                Action::Deleted=>"The account copy was removed. Sync is paused.",
                                _=>"This device and your account have different copies. Which one do you want to keep?"
                            });
                            let l=&self.library;
                            summary(ui,"This device",l.profiles.len(),l.profiles.iter().flat_map(|p|&p.mods).filter(|m|m.origin.is_some()).count(),l.bookmarks.len());
                            if let Some(s)=data{
                                let time=chrono::DateTime::from_timestamp(info.saved,0).map(|d|d.format("%b %d at %H:%M UTC").to_string()).unwrap_or_default();
                                summary(ui,&format!("Account  ·  {time}"),s.profiles.len(),s.profiles.iter().map(|p|p.mods.len()).sum(),s.bookmarks.len());
                            }
                            ui.horizontal_wrapped(|ui|{
                                if data.is_some() && ui.add_enabled(!busy,crate::ui_button(ui,"Review account copy")).clicked(){p.view=View::Review;}
                                if ui.add_enabled(!busy,egui::Button::new("Use this device")).clicked(){p.view=View::Replace;}
                            });
                        }
                    }
                    View::Review=>{
                        let Some(s)=data else{return};
                        let ready=review(ui,s,&self.library,&mut p.approved);
                        if game{ui.weak("Close Deadlock before applying these changes.");}
                        ui.horizontal(|ui|{
                            if ui.button("Back").clicked(){p.view=View::Main;p.approved=false;}
                            if ui.add_enabled(ready&&!busy&&!game,crate::ui_button(ui,"Use account copy")).clicked(){
                                apply=Some((info.clone(),p.approved));
                                p.open=false;
                            }
                        });
                        return
                    }
                    View::Replace|View::Delete=>{
                        let delete=p.view==View::Delete;
                        ui.label(if delete{"Delete all profiles, Autoexec commands, bookmarks and settings saved on lacrima.crygup.com? This signs you out here. Your Steam account and local files stay in place."}else{"Use this device’s profiles and settings on your account? This replaces the account copy."});
                        ui.horizontal(|ui|{
                            if ui.button("Back").clicked(){p.view=View::Main;}
                            if ui.add_enabled(!busy,crate::ui_button(ui,if delete{"Delete and sign out"}else{"Replace account copy"})).clicked(){
                                if delete {
                                    p.run(ctx,move|token|{
                                        let body=serde_json::to_string(&Save{revision,data:None}).unwrap();
                                        auth::request::<Account>("PUT","data",&token,Some(body)).map(|_|Reply::Deleted)
                                    });
                                }else{overwrite=Some(revision);}
                            }
                        });
                        return
                    }
                }
            }
            ui.separator();
            ui.horizontal_wrapped(|ui|{
                if ui.button("Refresh").clicked(){p.refresh();}
                if ui.button("Sign out").clicked(){p.logout();return}
                if can_delete && ui.button("Delete cloud data").clicked(){p.view=View::Delete;}
            });
        });
        if modal.should_close() || !p.open {
            p.open = false;
            if p.cancel.take().is_some() {
                p.pending = None;
            }
            p.view = View::Main;
            p.approved = false;
        }
        if let Some((info, approved)) = apply {
            self.apply_account(ctx, info, approved);
        } else if overwrite.is_some() {
            self.synchronize(ctx, overwrite);
        }
    }
    fn apply_account(&mut self, ctx: &Context, info: Account, approved: bool) {
        let p = &mut self.account;
        p.attempted = Some(info.backup.revision);
        p.due = Some(Instant::now());
        p.view = View::Main;
        let (root, l, c, token) = (
            self.root.clone(),
            self.library.clone(),
            ctx.clone(),
            p.token.clone(),
        );
        let presets = self
            .presets
            .entries
            .iter()
            .cloned()
            .map(Preset::Community)
            .collect();
        self.start(ctx, move || {
            sync::apply(&root, l, &info, presets, &c, approved, Some(&token))
        });
    }
}
