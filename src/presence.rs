use crate::discord_ipc::{Connection, Event};
use discord_rich_presence::activity::{Activity, Assets, Timestamps};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::File,
    io::{BufRead, BufReader, Seek, SeekFrom},
    os::windows::fs::MetadataExt,
    path::Path,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, PROCESS_SYNCHRONIZE, WaitForSingleObject},
};

const ART: &str = "https://lacrima.crygup.com/deadlock-status";
pub(crate) const APP: &str = "1577616391702323310";
const SECRET_PREFIX: &str = "deadlock-party-v1:";
const MAX_PARTY_SIZE: u8 = 6;

pub(crate) fn valid_party_code(code: &str) -> bool {
    code.len() == 5
        && code
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
}

pub(crate) fn invite_code(secret: &str) -> Option<&str> {
    secret
        .strip_prefix(SECRET_PREFIX)
        .filter(|code| valid_party_code(code))
}

#[derive(Deserialize)]
struct Party {
    size: u8,
    capacity: u8,
}

struct SharedParty {
    code: String,
    id: u64,
}

struct ClipboardChange {
    sequence: u32,
    changed: Option<Instant>,
}
#[derive(Default, Deserialize)]
#[serde(default)]
struct Hud {
    hero: String,
    name: Option<String>,
    hideout: Option<String>,
    low: bool,
    clock: Option<String>,
    brawl: bool,
    queued: bool,
    ranked: bool,
    pve: bool,
    round: String,
    show_rank: bool,
    hideout_players: u8,
    hide_hideout_count: bool,
    kda: String,
}
#[derive(Default)]
struct Status {
    map: String,
    queue: bool,
    ranked_queue: bool,
    hud: Hud,
    rank: String,
    start: Option<i64>,
    shared: Option<SharedParty>,
    party: Option<(Party, i64)>,
    copy_requested: Option<i64>,
    join_listening: Option<Instant>,
    join_ready: u64,
    join_typed: u64,
}
fn clean(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 110
        && !s.contains(['{', '}', '#', '<', '>'])
        && !s.chars().any(char::is_control)
}

// A chat message can quote a script marker. Accept markers only from the script log channel.
pub(crate) fn panorama_message(line: &str) -> Option<&str> {
    let (stamp, message) = line.trim_end().split_once("[PanoramaScript] ")?;
    (stamp.is_empty()
        || stamp
            .bytes()
            .all(|b| b.is_ascii_digit() || b"/-:. ".contains(&b)))
    .then_some(message)
}

impl Status {
    fn line(&mut self, line: &str, now: i64) {
        let script = panorama_message(line);
        // Older HUDs logged a copy on popup open. Only the dedicated Share action opts in.
        if script == Some("CRYGUP_PARTY_SHARE") {
            self.clear_share();
            self.copy_requested = Some(now);
        } else if let Some(json) = script.and_then(|s| s.strip_prefix("CRYGUP_PARTY ")) {
            self.party = serde_json::from_str::<Party>(json.trim())
                .ok()
                .filter(|p| {
                    (1..=MAX_PARTY_SIZE).contains(&p.capacity) && (1..=p.capacity).contains(&p.size)
                })
                .map(|p| (p, now));
            if self.party.is_none() {
                self.clear_share();
            }
        } else if script == Some("CRYGUP_JOIN_LISTENING") {
            self.join_listening = Some(Instant::now());
        } else if script == Some("CRYGUP_JOIN_TYPED") {
            self.join_typed += 1;
        } else if script == Some("CRYGUP_JOIN_READY") {
            self.join_ready += 1;
        } else if let Some((_, json)) = line.split_once("[PanoramaScript] CRYGUP_STATUS ") {
            if let Ok(hud) = serde_json::from_str::<Hud>(json.trim()) {
                if let Some((mins, secs)) = hud.clock.as_deref().and_then(|s| s.split_once(':'))
                    && let (Ok(m), Ok(s)) = (mins.parse::<u16>(), secs.parse::<u8>())
                    && s < 60
                {
                    let start = now - i64::from(m) * 60 - i64::from(s);
                    if self.start.is_none_or(|old| old.abs_diff(start) > 5) {
                        self.start = Some(start);
                    }
                }
                if hud.queued {
                    self.ranked_queue = hud.ranked;
                }
                self.hud = hud;
            }
        } else if let Some((_, json)) = line.split_once("[PanoramaScript] CRYGUP_RANK ") {
            if let Ok(rank) = serde_json::from_str::<String>(json.trim()) {
                self.rank = rank;
            }
        } else if let Some((_, map)) = line.split_once("[Client] Map:") {
            self.clear_share();
            if map.contains("dl_hideout") {
                self.ranked_queue = false;
            }
            self.map = map.trim().trim_matches('"').to_lowercase();
            self.queue = false;
            self.hud = Hud::default();
            self.start = None;
        } else if let Some((_, map)) = line.split_once("[Client] Created physics for ") {
            // Bot matches can report the staging map only, then load the play map in place.
            if self.map == "start" {
                self.map = map.trim().to_ascii_lowercase();
            }
        } else if line.contains("[GCClient] Send msg 9010 (k_EMsgClientToGCStartMatchmaking)") {
            self.queue = true;
        } else if line.contains("[GCClient] Send msg 9012 (k_EMsgClientToGCStopMatchmaking)") {
            self.queue = false;
        } else if line.contains("[Client] Disconnecting from server")
            || line.contains("LoopMode: menu")
        {
            self.clear_share();
            self.map.clear();
            self.start = None;
            self.queue = false;
            self.hud = Hud::default();
        }
    }
    fn clear_share(&mut self) {
        self.shared = None;
        self.copy_requested = None;
        self.party = None;
    }
    fn update_share(&mut self, now: i64, pid: u32, clipboard: &mut ClipboardChange) {
        let sequence = crate::party_clipboard::sequence();
        if sequence != clipboard.sequence {
            clipboard.sequence = sequence;
            clipboard.changed = Some(Instant::now());
        }
        if self
            .party
            .as_ref()
            .is_some_and(|(_, refreshed)| now - refreshed >= 25)
        {
            self.clear_share();
        }
        let Some(request) = self.copy_requested else {
            return;
        };
        if !(0..=3).contains(&(now - request)) {
            self.copy_requested = None;
            return;
        }
        if clipboard
            .changed
            .is_some_and(|at| at.elapsed() < Duration::from_secs(4))
            && let Some(code) = crate::party_clipboard::read_code(pid)
        {
            clipboard.changed = None;
            self.copy_requested = None;
            self.shared = getrandom::u64().ok().map(|id| SharedParty { code, id });
        }
    }
    fn available_lobby(&self) -> bool {
        self.map == "dl_hideout" && !self.queue && !self.hud.queued
    }
    fn discord_activity(&self, now: i64) -> Value {
        let mut data = json!(self.activity());
        if let Some(shared) = &self.shared
            && let Some((party, updated)) = &self.party
            && self.available_lobby()
            && party.size < party.capacity
            && (0..25).contains(&(now - updated))
        {
            data["party"] = json!({"id": format!("{:016x}", shared.id), "privacy": 0});
            if !self.hud.hide_hideout_count && self.hud.hideout_players == party.size {
                data["party"]["size"] = json!([party.size, party.capacity]);
            }
            data["secrets"] = json!({"join": format!("{SECRET_PREFIX}{}", shared.code)});
            data["supported_platforms"] = json!(["desktop"]);
        }
        data
    }
    fn activity(&self) -> Activity<'_> {
        let hud = &self.hud;
        let lobby = self.map == "dl_hideout";
        let searching = self.queue || (lobby && hud.queued);
        let playing = !self.map.is_empty() && !lobby && !searching;
        let details = if searching {
            "Searching for a game"
        } else if lobby {
            hud.hideout
                .as_deref()
                .filter(|s| clean(s))
                .unwrap_or("In the Hideout")
        } else if !playing {
            "Main menu"
        } else if hud.brawl || self.map.contains("street_brawl") {
            "Street Brawl"
        } else if hud.pve {
            "PvE"
        } else if self.map.contains("sandbox") {
            "Hero Sandbox"
        } else if self.map.contains("new_player") {
            "Tutorial"
        } else if self.ranked_queue {
            "Ranked match"
        } else if self.map.contains("midtown")
            || self.map == "street_test"
            || self.map == "street_test_bridge"
        {
            "Standard match"
        } else {
            "In a match"
        };
        let mut assets = Assets::new()
            .large_image(format!("{ART}/deadlock.png"))
            .large_text("Deadlock");
        let mut state = Vec::new();
        if let Some(name) = hud.name.as_deref().filter(|s| clean(s))
            && hud.hero.starts_with("hero_")
            && hud.hero.len() < 48
            && hud
                .hero
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c == b'_' || c.is_ascii_digit())
        {
            let variant = if playing && hud.low { "-critical" } else { "" };
            assets = assets
                .small_image(format!("{ART}/{}{variant}.png", hud.hero))
                .small_text(name);
        }
        if playing && hud.brawl && clean(&hud.round) && hud.round.chars().any(char::is_numeric) {
            state.push(hud.round.clone());
        }
        if playing
            && hud.kda.split('/').count() == 3
            && hud.kda.split('/').all(|n| n.parse::<u16>().is_ok())
        {
            state.push(format!("KDA {}", hud.kda));
        }
        if hud.show_rank && clean(&self.rank) {
            state.push(self.rank.clone());
        }
        let details = if lobby
            && !hud.hide_hideout_count
            && (1..=MAX_PARTY_SIZE).contains(&hud.hideout_players)
        {
            format!("{details} ({}/{MAX_PARTY_SIZE})", hud.hideout_players)
        } else {
            details.to_owned()
        };
        let mut activity = Activity::new()
            .name("Deadlock")
            .details(details)
            .assets(assets);
        let state = state.join(" · ");
        if !state.is_empty() {
            activity = activity.state(state.chars().take(120).collect::<String>());
        }
        if playing && let Some(start) = self.start {
            activity = activity.timestamps(Timestamps::new().start(start));
        }
        activity
    }
}
#[derive(Default)]
pub(crate) struct LogTail {
    created: Option<u64>,
    offset: u64,
    fragment: Vec<u8>,
}
impl LogTail {
    fn poll(&mut self, path: &Path, status: &mut Status, now: i64) -> std::io::Result<()> {
        self.read_lines(path, |line| match line {
            Some(line) => status.line(line, now),
            None => *status = Status::default(),
        })
    }
    pub(crate) fn read_lines(&mut self, path: &Path, mut handle: impl FnMut(Option<&str>)) -> std::io::Result<()> {
        // Source can replace the empty launch log before it starts writing HUD events.
        let mut file = File::open(path)?;
        let meta = file.metadata()?;
        if self.created != Some(meta.creation_time()) || meta.len() < self.offset {
            self.created = Some(meta.creation_time());
            self.offset = 0;
            self.fragment.clear();
            handle(None);
        }
        file.seek(SeekFrom::Start(self.offset))?;
        let mut reader = BufReader::new(file);
        loop {
            let bytes = reader.fill_buf()?;
            if bytes.is_empty() {
                return Ok(());
            }
            let end = bytes.iter().position(|b| *b == b'\n');
            let count = end.map_or(bytes.len(), |i| i + 1);
            let limit = count.min(32768 - self.fragment.len());
            self.fragment.extend_from_slice(&bytes[..limit]);
            reader.consume(count);
            self.offset += count as u64;
            if end.is_some() {
                if let Ok(line) = std::str::from_utf8(&self.fragment) {
                    handle(Some(line));
                }
                self.fragment.clear();
            }
        }
    }
}
enum JoinStep {
    Lobby,
    Entry(u64),
    Typed(u64),
}

struct PendingJoin {
    code: String,
    step: JoinStep,
    expires: Instant,
    focus_requested: bool,
}

impl PendingJoin {
    fn new(secret: &str) -> Option<Self> {
        Some(Self {
            code: invite_code(secret)?.to_owned(),
            step: JoinStep::Lobby,
            expires: Instant::now() + Duration::from_secs(180),
            focus_requested: false,
        })
    }

    // Return true when this accepted invite needs no more input.
    fn advance(&mut self, pid: u32, status: &Status) -> bool {
        if Instant::now() >= self.expires {
            return true;
        }
        if !status.available_lobby() {
            return !matches!(self.step, JoinStep::Lobby);
        }
        match self.step {
            JoinStep::Lobby
                if status
                    .join_listening
                    .is_some_and(|seen| seen.elapsed() < Duration::from_secs(15)) =>
            {
                let result = crate::invite_input::request_entry(pid, &mut self.focus_requested);
                if let Err(error) = result {
                    return error.kind() != std::io::ErrorKind::WouldBlock;
                }
                self.step = JoinStep::Entry(status.join_ready);
                self.expires = Instant::now() + Duration::from_secs(6);
            }
            JoinStep::Entry(previous) if status.join_ready > previous => {
                if crate::invite_input::type_code(pid, &self.code).is_err() {
                    return true;
                }
                self.step = JoinStep::Typed(status.join_typed);
                self.expires = Instant::now() + Duration::from_secs(4);
            }
            JoinStep::Typed(previous) if status.join_typed > previous => {
                let _ = crate::invite_input::submit(pid);
                return true;
            }
            _ => {}
        }
        false
    }
}

pub fn run(pid: u32, log: &Path) {
    run_connected(pid, log, None, None);
}

pub(crate) fn run_connected(
    pid: u32,
    log: &Path,
    mut ipc: Option<Connection>,
    early_secret: Option<String>,
) {
    let process = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    if process.is_null() {
        return;
    }
    let mut tail = LogTail::default();
    let mut status = Status::default();
    let mut last = None;
    let mut refreshed = 0;
    let mut retry = 0;
    let mut pending = early_secret.as_deref().and_then(PendingJoin::new);
    let mut clipboard = ClipboardChange {
        sequence: crate::party_clipboard::sequence(),
        changed: None,
    };
    let launch = Instant::now();
    while unsafe { WaitForSingleObject(process, 0) } == WAIT_TIMEOUT {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs() as i64;
        let _ = tail.poll(log, &mut status, now);
        status.update_share(now, pid, &mut clipboard);
        // Subscribe before the HUD loads so a cold launch can receive the invite.
        if ipc.is_none() && now >= retry {
            ipc = Connection::connect(APP).ok();
            last = None;
            retry = now + 3;
        }
        if let Some(client) = ipc.as_mut() {
            let result: std::io::Result<()> = (|| {
                for event in client.poll()? {
                    match event {
                        Event::Join(secret) => {
                            if let Some(join) = PendingJoin::new(&secret)
                                && pending.as_ref().is_none_or(|old| old.code != join.code)
                            {
                                pending = Some(join);
                            }
                        }
                        Event::ActivityReply(reply) => {
                            if let Some(path) = std::env::var_os("CRYGUP_STATUS_DIAGNOSTIC") {
                                let _ = std::fs::write(path, json!({"accepted":reply["evt"] != "ERROR","error_code":reply["data"]["code"]}).to_string());
                            }
                            if reply["evt"] == "ERROR" {
                                return Err(std::io::Error::other("Discord rejected the activity"));
                            }
                        }
                    }
                }
                let waiting = status.map.is_empty()
                    || status.map == "<empty>"
                    || (status.map == "dl_hideout" && status.hud.hero.is_empty());
                if last.is_some() || !waiting || launch.elapsed().as_secs() >= 30 {
                    let data = status.discord_activity(now);
                    if last.as_ref() != Some(&data) || now - refreshed >= 60 {
                        client.set_activity(pid, &data)?;
                        last = Some(data);
                        refreshed = now;
                    }
                }
                Ok(())
            })();
            if result.is_err() {
                ipc = None;
                retry = now + 3;
            }
        }
        if pending
            .as_mut()
            .is_some_and(|join| join.advance(pid, &status))
        {
            pending = None;
        }
        let interval = if pending.is_some() || launch.elapsed().as_secs() < 5 {
            200
        } else {
            900
        };
        if unsafe { WaitForSingleObject(process, interval) } != WAIT_TIMEOUT {
            break;
        }
    }
    if let Some(mut client) = ipc {
        let _ = client.set_activity(pid, &Value::Null);
    }
    unsafe { CloseHandle(process) };
}
