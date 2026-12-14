mod avatar;
mod profile_view;
use crate::{account, settings};
use eframe::egui;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    sync::mpsc::{self, Receiver, TryRecvError},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

const PAGE_SIZE: usize = 10;
const STEAM_BASE: u64 = 76561197960265728;
type Result<T> = std::result::Result<T, String>;

fn run<T: Send + 'static>(
    ctx: &egui::Context,
    job: impl FnOnce() -> Result<T> + Send + 'static,
) -> Receiver<Result<T>> {
    let (tx, rx) = mpsc::channel();
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        let _ = tx.send(job());
        ctx.request_repaint();
    });
    rx
}

fn take<T>(pending: &mut Option<Receiver<Result<T>>>) -> Option<Result<T>> {
    let result = match pending.as_ref()?.try_recv() {
        Ok(value) => value,
        Err(TryRecvError::Empty) => return None,
        Err(TryRecvError::Disconnected) => Err("The request stopped. Try again.".into()),
    };
    *pending = None;
    Some(result)
}

fn timestamp() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
fn date(timestamp: i64, format: &str) -> String {
    chrono::DateTime::from_timestamp(timestamp, 0)
        .map(|d| d.format(format).to_string())
        .unwrap_or_default()
}

#[derive(Deserialize, Default)]
struct Privacy {
    hidden: bool,
    pending: bool,
    restore_until: i64,
    resume_at: i64,
}

#[derive(Deserialize, Default)]
struct Stats {
    games: u64,
    wins: u64,
    decided: u64,
    kills: Option<u64>,
    deaths: Option<u64>,
    assists: Option<u64>,
}

#[derive(Deserialize)]
struct Participant {
    net_worth: Option<u64>,
    account_id: Option<u32>,
    name: Option<String>,
    hero_id: Option<u32>,
    kills: Option<u64>,
    deaths: Option<u64>,
    assists: Option<u64>,
}
#[derive(Deserialize)]
struct Match {
    result_status: Option<String>,
    match_id: u64,
    start_time: i64,
    mode: String,
    queue_mode: Option<u32>,
    duration_s: Option<u32>,
    player_team: Option<u32>,
    net_worth: Option<u64>,
    win_streak: Option<u64>,
    #[serde(default)]
    teammates: Vec<Participant>,
    #[serde(default)]
    opponents: Vec<Participant>,
    #[serde(default)]
    allies: Vec<u32>,
    #[serde(default)]
    enemies: Vec<u32>,
    outcome: Option<u32>,
    won: Option<bool>,
    kills: Option<u64>,
    deaths: Option<u64>,
    assists: Option<u64>,
}
#[derive(Deserialize)]
struct Hero {
    hero_id: Option<u32>,
    #[serde(flatten)]
    stats: Stats,
}
#[derive(Deserialize)]
struct Partner {
    mode: String,
    account_id: u32,
    name: Option<String>,
    games: u64,
    wins: u64,
    decided: u64,
    tied: u64,
}
#[derive(Deserialize)]
struct Player {
    found: bool,
    name: Option<String>,
    avatar: Option<String>,
    account_id: Option<u32>,
    stats: Option<Stats>,
    #[serde(default)]
    matches: Vec<Match>,
    match_total: Option<u64>,
    #[serde(default)]
    heroes: Vec<Hero>,
    #[serde(default)]
    heroes_by_mode: BTreeMap<String, Vec<Hero>>,
    #[serde(default)]
    avg_souls: BTreeMap<String, Option<u64>>,
    #[serde(default)]
    total_souls: BTreeMap<String, Option<u64>>,
    #[serde(default)]
    match_seconds: BTreeMap<String, Option<u64>>,
    #[serde(skip)]
    steam_hours: Option<f64>,
    #[serde(default)]
    partners: Vec<Partner>,
    #[serde(default)]
    duos: Vec<Partner>,
    error: Option<String>,
}
fn number(value: u64) -> String {
    let digits = value.to_string();
    let mut output = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, digit) in digits.bytes().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            output.push(',');
        }
        output.push(digit as char);
    }
    output
}

fn kda(k: Option<u64>, d: Option<u64>, a: Option<u64>) -> String {
    let n = |v: Option<u64>| v.map(number).unwrap_or_else(|| "–".into());
    format!("{} / {} / {}", n(k), n(d), n(a))
}

fn steam_account(input: &str) -> Result<u32> {
    let bad = || "Enter a Steam profile link or a valid Steam ID.".to_owned();
    let text = input.trim();
    let path = text
        .strip_prefix("https://")
        .or_else(|| text.strip_prefix("http://"))
        .unwrap_or(text);
    let path = path.strip_prefix("www.").unwrap_or(path);
    let mut id = text.to_owned();
    if let Some(path) = path.strip_prefix("steamcommunity.com/") {
        let path = path
            .split(['?', '#'])
            .next()
            .unwrap_or("")
            .trim_end_matches('/');
        let (kind, value) = path.split_once('/').ok_or_else(bad)?;
        match kind {
            "profiles" => id = value.to_owned(),
            "id" if !value.is_empty()
                && value.len() <= 64
                && value
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"_-".contains(&c)) =>
            {
                let url = format!("https://steamcommunity.com/id/{value}/?xml=1");
                let result = crate::online::curl(&url, 512 * 1024, 12, &[])
                    .output()
                    .map_err(|_| "Could not reach Steam.")?;
                if !result.status.success() {
                    return Err("Steam could not resolve this profile link.".into());
                }
                let reply = String::from_utf8_lossy(&result.stdout);
                id = reply
                    .split_once("<steamID64>")
                    .and_then(|(_, tail)| tail.split_once("</steamID64>"))
                    .map(|(v, _)| v.trim().to_owned())
                    .ok_or("Steam could not resolve this profile link.")?;
            }
            _ => return Err(bad()),
        }
    } else if let Some(value) = text.strip_prefix("[U:1:").and_then(|v| v.strip_suffix(']')) {
        id = value.to_owned();
    } else if let Some(value) = text
        .strip_prefix("STEAM_0:")
        .or_else(|| text.strip_prefix("STEAM_1:"))
    {
        let (bit, n) = value.split_once(':').ok_or_else(bad)?;
        if !matches!(bit, "0" | "1") {
            return Err(bad());
        }
        id = n
            .parse::<u32>()
            .ok()
            .and_then(|n| n.checked_mul(2))
            .and_then(|n| n.checked_add(u32::from(bit == "1")))
            .ok_or_else(bad)?
            .to_string();
    }
    let raw = id.parse::<u64>().map_err(|_| bad())?;
    u32::try_from(raw.checked_sub(STEAM_BASE).unwrap_or(raw))
        .ok()
        .filter(|n| *n != 0)
        .ok_or_else(bad)
}

#[derive(Default)]
pub struct Panel {
    actor: Option<u32>,
    privacy: Option<Privacy>,
    policy_job: Option<Receiver<Result<Privacy>>>,
    checked: Option<Instant>,
    policy_error: Option<String>,
    confirm: bool,
    external: bool,
    tabs: [LookupTab; 2],
    names: avatar::PlayerNames,
}

enum Action {
    Page(usize),
    Partner(u32),
    Matches(MatchView),
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct MatchView {
    mode: &'static str,
    sort: &'static str,
}

impl Default for MatchView {
    fn default() -> Self {
        Self {
            mode: "all",
            sort: "newest",
        }
    }
}

#[derive(Default)]
struct LookupTab {
    query: String,
    visited: bool,
    page: usize,
    hero_mode: &'static str,
    hero_sort: profile_view::HeroSort,
    metric_views: [usize; 6],
    time_mode: usize,
    match_view: MatchView,
    avatar: avatar::Avatar,
    show_friends: bool,
    result: Option<Player>,
    search_job: Option<Receiver<Result<Player>>>,
    search_error: Option<String>,
    requested_page: Option<(usize, MatchView)>,
}
impl Panel {
    pub fn session(&mut self, actor: Option<u32>) {
        if self.actor != actor {
            *self = Self {
                actor,
                ..Default::default()
            };
        }
    }

    fn policy(&mut self, ctx: &egui::Context, action: &'static str) {
        let Some(actor) = self.actor else { return };
        self.checked = Some(Instant::now());
        self.policy_error = None;
        self.policy_job = Some(run(ctx, move || {
            let reply = account::tracker_request(
                "privacy",
                json!({"account_id":actor,"action":action}).to_string(),
            )?;
            serde_json::from_value(reply).map_err(|_| "Invalid privacy response.".into())
        }));
    }
    pub fn blocked(&self) -> bool {
        self.privacy
            .as_ref()
            .is_some_and(|p| p.pending || p.resume_at > timestamp())
    }
    pub fn settings(&mut self, ui: &mut egui::Ui, signed: bool, filter: &mut settings::SettingsFilter) {
        if let Some(result) = take(&mut self.policy_job) {
            match result {
                Ok(p) => {
                    self.privacy = Some(p);
                    self.policy_error = None;
                }
                Err(e) => {
                    self.policy_error = Some(e);
                    self.privacy = None;
                }
            }
        }
        if signed
            && self.policy_job.is_none()
            && self
                .checked
                .is_none_or(|t| t.elapsed() >= Duration::from_secs(30))
        {
            self.policy(ui.ctx(), "status");
        }
        let now = timestamp();
        let ready = signed && self.privacy.is_some() && self.policy_job.is_none();
        let p = self.privacy.as_ref();
        let hidden = p.is_some_and(|p| p.hidden);
        let deleted = p.is_some_and(|p| p.pending);
        let restore = p.is_some_and(|p| p.pending && p.restore_until > now);
        let resume = p.map(|p| p.resume_at).unwrap_or(0);
        if filter.row(ui, "Stat Tracking", "Hide my data from other users privacy player lookup saved stats") {
            let action = ui
                .add_enabled_ui(ready && !deleted, |ui| {
                    settings::switch(
                        ui,
                        "Hide my data from other users",
                        "Only you can look up your saved stats.",
                        hidden,
                    )
                })
                .inner;
            if action {
                self.policy(ui.ctx(), if hidden { "show" } else { "hide" });
            }
        }
        if filter.row(ui, "Stat Tracking", "Player data delete restore saved stats and match history") {
            let detail = if restore {
                format!(
                    "Restore by {}.",
                    date(
                        self.privacy.as_ref().unwrap().restore_until,
                        "%b %d at %H:%M UTC"
                    )
                )
            } else if resume > now {
                format!(
                    "Tracking can resume {}.",
                    date(resume, "%b %d at %H:%M UTC")
                )
            } else {
                "Remove your saved player stats and match history.".into()
            };
            let mut row = settings::action_group(ui, "Player data", &detail, 160.);
            let label = if restore {
                "Restore my data"
            } else {
                "Delete all my data"
            };
            if row
                .add_enabled(
                    ready && (!deleted || restore),
                    egui::Button::new(label).min_size(egui::vec2(160., 38.)),
                )
                .clicked()
            {
                if restore {
                    self.policy(ui.ctx(), "restore");
                } else {
                    self.confirm = true;
                }
            }
            if let Some(error) = &self.policy_error {
                ui.weak(error);
            }
        }
        if self.confirm {
            let modal=crate::profile_modal(ui.ctx(),"delete player stats").show(ui.ctx(),|ui|{
                crate::profile_modal_size(ui);
                ui.heading("Delete all my tracked data?");
                ui.label("Your stats disappear from Player lookup immediately. You have 24 hours to restore them before deletion becomes permanent.");
                ui.label("Tracking pauses for seven days, even if you restore your data. Other players keep their own match records.");
                ui.horizontal(|ui|{if ui.button("Cancel").clicked(){self.confirm=false;}
                    if ui.add_enabled(ready,egui::Button::new("Delete my data")).clicked(){
                        self.confirm=false;self.tabs=Default::default();self.policy(ui.ctx(),"delete");
                    }
                });
            });
            if modal.should_close() {
                self.confirm = false;
            }
        }
    }
    pub fn lookup(&mut self, ui: &mut egui::Ui) {
        let Some(actor) = self.actor else {
            ui.label("Sign in with Steam under Settings to look up players.");
            return;
        };
        let external = self.external;
        let tab = &mut self.tabs[usize::from(external)];
        tab.visited = true;
        tab.receive();
        let (switch, submit) = profile_view::search_controls(ui, tab, external);
        if switch {
            let seed = tab.query.clone();
            self.external = !external;
            let other = &mut self.tabs[usize::from(self.external)];
            if !other.visited {
                other.query = seed;
            }
            ui.ctx().request_repaint();
            return;
        }
        if submit {
            tab.search(ui.ctx(), actor, external, None);
        }
        if let Some(error) = &tab.search_error {
            ui.vertical_centered(|ui| ui.colored_label(crate::colors(ui).error, error));
        }
        let Some(player) = &mut tab.result else {
            return;
        };
        if !player.found {
            ui.vertical_centered(|ui| ui.weak("No player data available from this source."));
            return;
        }
        if player.name.as_deref().is_none_or(str::is_empty)
            && let Some(id) = player.account_id
            && let Some(name) = self.names.resolve(ui.ctx(), id)
        {
            player.name = Some(name.to_owned());
        }
        let avatar = player
            .account_id
            .and_then(|id| tab.avatar.texture(ui.ctx(), id, player.avatar.as_deref()));
        match profile_view::profile(
            ui,
            player,
            external,
            &mut tab.hero_mode,
            &mut tab.hero_sort,
            &mut tab.metric_views,
            &mut tab.time_mode,
            &mut tab.show_friends,
            tab.match_view,
            tab.page,
            tab.search_job.is_none(),
            avatar,
            &mut self.names,
        ) {
            Some(Action::Partner(id)) => {
                tab.query = id.to_string();
                tab.search(ui.ctx(), actor, external, None);
            }
            Some(Action::Matches(view)) if view != tab.match_view => {
                tab.search(ui.ctx(), actor, external, Some((0, view)));
            }
            Some(Action::Page(page)) if page != tab.page && tab.search_job.is_none() => {
                tab.search(ui.ctx(), actor, external, Some((page, tab.match_view)));
            }
            _ => {}
        }
    }
}

impl LookupTab {
    fn search(
        &mut self,
        ctx: &egui::Context,
        actor: u32,
        external: bool,
        requested: Option<(usize, MatchView)>,
    ) {
        let query = self.query.clone();
        let source = if external { "deadlock-api" } else { "lacrima" };
        let current = self.result.as_ref().and_then(|p| p.account_id);
        let (page, view) = requested.unwrap_or_default();
        self.requested_page = requested;
        self.search_error = None;
        if requested.is_none() {
            self.result = None;
            self.page = 0;
            self.match_view = view;
            self.hero_mode = "all";
            self.metric_views = [0; 6];
            self.time_mode = 0;
            self.show_friends = false;
        }
        self.search_job = Some(run(ctx, move || {
            let target = if requested.is_some() {
                current.ok_or("Look up a player first.")?
            } else {
                steam_account(&query)?
            };
            let reply = account::tracker_request(
                "lookup",
                json!({
                    "account_id": actor, "target": target, "source": source,
                    "offset": page * PAGE_SIZE, "limit": PAGE_SIZE, "mode": view.mode,
                    "sort": view.sort, "page_only": requested.is_some(),
                })
                .to_string(),
            )?;
            let mut player: Player = serde_json::from_value(reply).map_err(|_| "Invalid player response.")?;
            if requested.is_none() && player.found && player.account_id == Some(target) {
                player.steam_hours = account::deadlock_hours(STEAM_BASE + u64::from(target));
            }
            Ok(player)
        }));
    }

    fn receive(&mut self) {
        let Some(result) = take(&mut self.search_job) else {
            return;
        };
        let requested = self.requested_page.take();
        match result {
            Err(e) => self.search_error = Some(e),
            Ok(player) if player.error.is_some() => self.search_error = player.error,
            Ok(player) => {
                if let Some((page, view)) = requested
                    && player.found
                    && let Some(old) = self.result.as_mut()
                {
                    old.matches = player.matches;
                    old.match_total = player.match_total;
                    self.match_view = view;
                    self.page = page;
                } else {
                    self.result = Some(player);
                    self.page = 0;
                }
            }
        }
    }
}
