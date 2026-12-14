mod steam;
use super::{Preferences, cache, dir, read, save};
use crate::{account, deadlock, invite_launch, vpk::Result};
use eframe::egui;
use prost::Message;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    os::windows::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    time::{Duration, Instant},
};
const SWITCH: &str = "--track-full-history";
const DAY: i64 = 86400;
const REQUEST_SPACING: Duration = Duration::from_secs(10);
fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
}
#[derive(Default)]
pub(super) struct Controller {
    child: Option<Child>,
    owner: Option<u32>,
    next: Option<Instant>,
}
impl Controller {
    pub fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            drop(child.stdin.take());
            let _ = child.kill();
            let _ = child.wait();
        }
        self.next = Some(Instant::now() + Duration::from_secs(10));
    }
    pub fn update(&mut self, root: &Path, owner: Option<u32>, ctx: &egui::Context) {
        if self.owner != owner {
            self.stop();
            self.owner = owner;
            self.next = None;
        }
        let Some(owner) = owner else { return };
        if self.next.is_some_and(|t| Instant::now() < t) {
            return;
        }
        self.next = Some(Instant::now() + Duration::from_secs(3));
        ctx.request_repaint_after(Duration::from_secs(3));
        if !deadlock::processes().is_ok_and(|p| p.game.is_none() && p.steam.is_some()) {
            if self.child.is_some() {
                self.stop();
            }
            return;
        }
        if let Some(c) = self.child.as_mut() {
            if c.try_wait().ok().flatten().is_none() {
                return;
            }
            self.child = None;
        }
        let folder = dir(root, owner);
        if waiting_for_history(&folder, now()) {
            self.next = Some(Instant::now() + Duration::from_secs(30));
            ctx.request_repaint_after(Duration::from_secs(30));
            return;
        }
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        self.child = Command::new(exe)
            .args([SWITCH, &owner.to_string()])
            .env("SteamAppId", "1422450")
            .env("SteamGameId", "1422450")
            .stdin(Stdio::piped())
            .creation_flags(0x08000000 | 0x00004000)
            .spawn()
            .ok();
        if self.child.is_none() {
            self.next = Some(Instant::now() + Duration::from_secs(60));
        }
    }
}
fn waiting_for_history(folder: &Path, at: i64) -> bool {
    let next = read::<i64>(&folder.join("history-next.json")).unwrap_or(i64::MAX);
    if next <= at {
        return false;
    }
    // Older builds scheduled the daily budget reset one minute after midnight UTC.
    if next == (at / DAY + 1) * DAY + 60 && !folder.join("full-history-error.txt").exists()
        && let Ok(work) = read::<Work>(&folder.join("full-history.json"))
        && (work.accounts.values().any(|c| c.due <= at) || work.next_board(at).is_some())
    {
        return false;
    }
    true
}

impl Drop for Controller {
    fn drop(&mut self) {
        self.stop();
    }
}
#[derive(Default, Serialize, Deserialize)]
struct Cursor {
    before: u64,
    newest: u64,
    previous: u64,
    due: i64,
}
#[derive(Default, Serialize, Deserialize)]
struct Work {
    accounts: BTreeMap<u32, Cursor>,
    pending: BTreeMap<u64, u32>,
    #[serde(default)]
    retry_after: BTreeMap<u64, i64>,
    #[serde(default)]
    last_board_check: BTreeMap<u32, i64>,
    #[serde(default)]
    boards_resume_at: i64,
    handled: BTreeSet<u64>,
    day: i64,
    pages: u32,
    boards: u32,
}
#[derive(Message)]
struct HistoryReq {
    #[prost(uint32, tag = "1")]
    account: u32,
    #[prost(uint64, tag = "2")]
    cursor: u64,
}
#[derive(Message)]
struct Page {
    #[prost(uint32, tag = "1")]
    result: u32,
    #[prost(uint64, tag = "2")]
    next: u64,
    #[prost(message, repeated, tag = "3")]
    matches: Vec<Entry>,
}
#[derive(Message)]
struct Entry {
    #[prost(uint64, tag = "1")]
    id: u64,
    #[prost(uint32, tag = "19")]
    queue: u32,
}
#[derive(Message)]
struct BoardReq {
    #[prost(uint64, tag = "1")]
    id: u64,
}
#[derive(Message)]
struct Access {
    #[prost(uint32, tag = "1")]
    result: u32,
    #[prost(uint32, tag = "3")]
    salt: u32,
    #[prost(uint32, tag = "5")]
    cluster: u32,
}
enum BoardOutcome {
    Finished,
    RetryAfter(i64),
    RateLimited,
}

impl Work {
    fn record_board(&mut self, id: u64, outcome: BoardOutcome, at: i64) {
        match outcome {
            BoardOutcome::Finished => {
                self.pending.remove(&id);
                self.retry_after.remove(&id);
                self.handled.insert(id);
            }
            BoardOutcome::RetryAfter(delay) => {
                self.retry_after.insert(id, at + delay);
            }
            BoardOutcome::RateLimited => {
                self.boards_resume_at = at + 3600;
            }
        }
    }

    fn next_board(&self, at: i64) -> Option<(u64, u32)> {
        if at < self.boards_resume_at {
            return None;
        }
        self.pending.iter()
            .filter(|(id, _)| self.retry_after.get(id).copied().unwrap_or(0) <= at)
            .min_by_key(|(id, subject)| (
                self.last_board_check.get(subject).copied().unwrap_or(0),
                std::cmp::Reverse(**id),
            ))
            .map(|(&id, &subject)| (id, subject))
    }

    fn next_due(&self, at: i64) -> i64 {
        let board = self.pending.keys()
            .map(|id| self.retry_after.get(id).copied().unwrap_or(0))
            .min().map(|due| due.max(self.boards_resume_at));
        self.accounts.values().map(|c| c.due).chain(board)
            .min().unwrap_or(at + DAY).max(at + 60)
    }

    fn page(&mut self, subject: u32, owner: u32, page: Page) -> Result<()> {
        let c = self.accounts.entry(subject).or_default();
        if page.result == 2 {
            c.due = now() + DAY;
            return Ok(());
        }
        if page.result != 1 {
            return Err(format!("Deadlock deferred history ({}).", page.result).into());
        }
        if page.matches.len() > 1000
            || page.matches.iter().any(|m| m.id == 0)
            || page.next != 0
                && (page.matches.is_empty() || (c.before != 0 && page.next >= c.before))
        {
            return Err("Unexpected history page.".into());
        }
        if c.before == 0 {
            c.previous = c.newest;
        }
        let mut caught_up = false;
        for m in page.matches {
            if c.previous > 0 && m.id <= c.previous {
                caught_up = true;
                continue;
            }
            c.newest = c.newest.max(m.id);
            if matches!(m.queue, 1 | 4 | 7 | 8 | 9) && !self.handled.contains(&m.id) {
                let s = self.pending.entry(m.id).or_insert(subject);
                if subject == owner {
                    *s = owner;
                }
            }
        }
        if caught_up || page.next == 0 {
            c.before = 0;
            c.due = now() + DAY;
        } else {
            c.before = page.next;
            c.due = now();
        }
        Ok(())
    }
}
fn allowed(folder: &Path, owner: u32) -> bool {
    read::<Preferences>(&folder.join("preferences.json")).is_ok_and(|p| p.enabled && p.full_history)
        && invite_launch::active_steam_account() == Some(owner)
        && !account::tracking_session().is_empty()
        && deadlock::processes().is_ok_and(|p| p.game.is_none())
}
fn verify_submit(folder: &Path, owner: u32, subject: u32, id: u64, access: &Access) -> Result<BoardOutcome> {
    if access.salt == 0 || access.cluster == 0 || access.cluster > 65535 {
        return Ok(BoardOutcome::RetryAfter(3600));
    }
    let host = format!(
        "replay{}.valve.net/1422450/{}_{}.meta.bz2",
        access.cluster, id, access.salt
    );
    let fetch = |scheme: &str| {
        crate::online::system_tool("curl.exe")
            .args([
                "-q",
                "--silent",
                "--fail",
                "--write-out",
                "%{http_code}",
                "--max-filesize",
                "4194304",
                "--connect-timeout",
                "5",
                "--max-time",
                "16",
            ])
            .arg("--")
            .arg(format!("{scheme}://{host}"))
            .output()
    };
    let mut result = fetch("https")?;
    // Some Valve replay nodes support only HTTP. The server independently downloads and verifies the same payload.
    if result.status.code() == Some(35) {
        result = fetch("http")?;
    }
    let (payload, status) = result.stdout.split_at(result.stdout.len().saturating_sub(3));
    if status == b"429" {
        return Ok(BoardOutcome::RateLimited);
    }
    if !result.status.success() || status != b"200" {
        let delay = if matches!(status, b"403" | b"404" | b"410") { DAY } else { 3600 };
        return Ok(BoardOutcome::RetryAfter(delay));
    }
    let Some((game, digest)) = cache::decode_scoreboard(payload, id) else {
        return Ok(BoardOutcome::RetryAfter(DAY));
    };
    if game.mode().is_none() {
        return Ok(BoardOutcome::Finished);
    }
    if !game.players.iter().any(|p| p.account_id == subject) {
        return Ok(BoardOutcome::RetryAfter(DAY));
    }
    if !allowed(folder, owner) {
        return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
    }
    let mut doc = serde_json::json!({"account_id":owner,"match_id":id,"cluster":access.cluster,"salt":access.salt,"digest":digest,
        "stats_only":false,"standard":true,"ranked":true,"street_brawl":true,"since":0});
    if subject != owner {
        doc["participant_id"] = subject.into();
    }
    if account::submit_reference(doc.to_string())?["queued"] != true {
        return Ok(BoardOutcome::RetryAfter(3600));
    }
    Ok(BoardOutcome::Finished)
}
fn batch(folder: &Path, owner: u32) -> Result<i64> {
    let root = folder
        .parent()
        .and_then(Path::parent)
        .ok_or("Missing library.")?;
    let steam_root = deadlock::steam_root().ok_or("Steam is unavailable.")?;
    let library = deadlock::read_library(fs::File::open(root.join("library.json"))?)?;
    let install = library
        .install
        .or_else(|| deadlock::detect(&steam_root))
        .ok_or("Deadlock is unavailable.")?;
    let file = folder.join("full-history.json");
    let mut w: Work = read(&file)?;
    let today = now() / DAY;
    if w.day != today {
        w.day = today;
        w.pages = 0;
        w.boards = 0;
    }
    let mut steam = steam::Steam::connect(&install, owner)?;
    steam.request(4006, 4004, &[])?;
    let mut peers = steam.friends()?;
    peers.insert(owner);
    w.accounts.retain(|id, _| peers.contains(id));
    w.last_board_check.retain(|id, _| peers.contains(id));
    w.pending.retain(|_, id| peers.contains(id));
    for id in peers {
        w.accounts.entry(id).or_default();
    }
    let sent: BTreeMap<u64, u8> = read(&folder.join("submitted.json"))?;
    for turn in 0..12 {
        if !allowed(folder, owner) {
            return Ok(now() + 60);
        }
        let page = w
            .accounts
            .iter()
            .filter(|(_, c)| c.due <= now())
            .min_by_key(|(id, c)| (c.due, **id != owner, **id))
            .map(|(&id, c)| (id, c.before));
        w.pending
            .retain(|id, _| !sent.get(id).is_some_and(|n| n & 16 != 0));
        w.retry_after.retain(|id, _| w.pending.contains_key(id));
        let board = w.next_board(now());
        if let Some((id, subject)) = board.filter(|_| turn % 2 == 1 || page.is_none()) {
            w.boards += 1;
            w.retry_after.insert(id, now() + 3600);
            save(&file, &w)?;
            let reply = steam.request(9167, 9168, &BoardReq { id }.encode_to_vec());
            let access = match reply {
                Ok(bytes) => Access::decode(&bytes[..]).ok(),
                Err(e) if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) => None,
                Err(e) => return Err(e),
            };
            let outcome = match access {
                Some(access) => match access.result {
                    1 if subject == owner || steam.friends()?.contains(&subject) => {
                        verify_submit(folder, owner, subject, id, &access)?
                    }
                    1 | 6 => BoardOutcome::Finished, // No longer a friend, or an invalid match.
                    2 => BoardOutcome::RetryAfter(DAY), // Permission denied for this scoreboard.
                    5 => BoardOutcome::RateLimited,
                    0 | 7 | 8 => BoardOutcome::RetryAfter(3600), // Failed, in progress, or timed out.
                    code => return Err(format!("Deadlock deferred the scoreboard ({code}).").into()),
                },
                None => BoardOutcome::RetryAfter(3600),
            };
            if !matches!(outcome, BoardOutcome::RateLimited) {
                w.last_board_check.insert(subject, now());
            }
            w.record_board(id, outcome, now());
        } else if let Some((id, cursor)) = page {
            w.pages += 1;
            if let Some(c) = w.accounts.get_mut(&id) {
                c.due = now() + 3600;
            }
            save(&file, &w)?;
            let reply = steam.request(
                9112,
                9113,
                &HistoryReq { account: id, cursor }.encode_to_vec(),
            );
            match reply {
                Ok(bytes) => w.page(id, owner, Page::decode(&bytes[..])?)?,
                // This friend's cursor is already saved for a later retry.
                Err(e) if e.downcast_ref::<std::io::Error>()
                    .is_some_and(|e| e.kind() == std::io::ErrorKind::TimedOut) => (),
                Err(e) => return Err(e),
            }
        } else {
            save(&file, &w)?;
            return Ok(w.next_due(now()));
        }
        save(&file, &w)?;
        std::thread::sleep(REQUEST_SPACING);
    }
    Ok(now() + 60)
}
pub(super) fn run_if_requested() -> bool {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some(SWITCH) {
        return false;
    }
    let Some(owner) = args.next().and_then(|s| s.parse::<u32>().ok()) else {
        return true;
    };
    std::thread::spawn(|| {
        let mut byte = [0u8; 1];
        let _ = std::io::stdin().read(&mut byte);
        std::process::exit(0);
    });
    let Ok(root) = invite_launch::data_dir() else {
        return true;
    };
    let folder = dir(&root, owner);
    if !allowed(&folder, owner) {
        return true;
    }
    let Ok(lock) = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(folder.join("full-history.lock"))
    else {
        return true;
    };
    if lock.try_lock().is_err() {
        return true;
    }
    let next = folder.join("history-next.json");
    if waiting_for_history(&folder, now()) {
        return true;
    }
    // The controller can stop this process before the batch returns.
    let _ = save(&next, &(now() + 60));
    let result = batch(&folder, owner).or_else(|error| {
        if error.downcast_ref::<std::io::Error>().is_some_and(|e| e.kind() == std::io::ErrorKind::Interrupted) {
            Ok(now() + 60)
        } else {
            Err(error)
        }
    });
    match result {
        Ok(at) => {
            let _ = save(&next, &at);
            let _ = fs::remove_file(folder.join("full-history-error.txt"));
        }
        Err(e) => {
            let _ = save(&next, &(now() + 3600));
            let _ = fs::write(folder.join("full-history-error.txt"), e.to_string());
        }
    }
    true
}
