mod parallel;
mod routes;
pub(crate) use parallel::RangeSource;

use crate::{online, vpk::Result};
use eframe::egui;
use std::{
    fs::File,
    io::Read,
    path::Path,
    process::Stdio,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const POLL: Duration = Duration::from_millis(120);
pub const CANCELLED: &str = "Download cancelled.";

#[derive(Default, Clone)]
pub struct Progress(Arc<Mutex<State>>);

#[derive(Default)]
struct State {
    name: String,
    step: &'static str,
    bytes: u64,
    total: Option<u64>,
    speed: f64,
    downloading: bool,
    reading_directory: bool,
    paused: bool,
    cancel: bool,
    restart: bool,
    connections: usize,
    interactive: bool,
    mirror: bool,
    switching: bool,
    attempt_start: Option<Instant>,
    failure: Option<String>,
}

struct Rate {
    start: u64,
    last: u64,
    at: Instant,
}

impl Rate {
    fn new(start: u64) -> Self {
        Self {
            start,
            last: start,
            at: Instant::now(),
        }
    }

    fn update(&mut self, s: &mut State, bytes: u64) {
        s.bytes = bytes;
        if bytes <= self.start || s.paused {
            return;
        }
        s.step = "Downloading";
        let elapsed = self.at.elapsed().as_secs_f64();
        if elapsed >= 1.0 {
            let rate = bytes.saturating_sub(self.last) as f64 / elapsed;
            s.speed = if self.last == self.start || rate == 0.0 {
                rate
            } else {
                0.4 * rate + 0.6 * s.speed
            };
            self.at = Instant::now();
            self.last = bytes;
        } else if self.last == self.start && elapsed >= 0.2 {
            s.speed = (bytes - self.start) as f64 / elapsed;
        }
    }
}

fn amount(bytes: f64) -> String {
    if bytes >= 1_000_000.0 {
        format!("{:.1} MB", bytes / 1_000_000.0)
    } else if bytes >= 1_000.0 {
        format!("{:.0} kB", bytes / 1_000.0)
    } else {
        format!("{bytes:.0} B")
    }
}

impl Progress {
    pub fn interactive() -> Self {
        let p = Self::default();
        p.0.lock().unwrap().interactive = true;
        p
    }
    pub fn cancel(&self) {
        self.0.lock().unwrap().cancel = true;
    }
    pub fn cancelled(&self) -> bool {
        let s = self.0.lock().unwrap();
        s.cancel || s.switching
    }
    pub(crate) fn fraction(&self) -> Option<f32> {
        let s = self.0.lock().unwrap();
        let total = s.total.filter(|n| *n > 0 && !s.reading_directory)?;
        Some(s.bytes.min(total) as f32 / total as f32)
    }
    pub(crate) fn is_paused(&self) -> bool {
        self.0.lock().unwrap().paused
    }
    pub(crate) fn can_pause(&self) -> bool {
        let s = self.0.lock().unwrap();
        s.downloading && !s.paused && !s.cancel
    }
    pub(crate) fn pause(&self) {
        let mut s = self.0.lock().unwrap();
        if s.downloading && !s.cancel {
            s.paused = true;
            s.step = "Paused";
        }
    }
    pub(crate) fn resume(&self) {
        let mut s = self.0.lock().unwrap();
        if s.paused {
            s.paused = false;
            s.step = "Connecting…";
        }
    }
    pub(crate) fn prepared(&self, done: usize, total: usize) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        if s.cancel {
            return Err(CANCELLED.into());
        }
        s.bytes = done as u64;
        s.total = Some(total as u64);
        Ok(())
    }
    pub(crate) fn read_zip_directory<T>(&self, read: impl FnOnce() -> Result<T>) -> Result<T> {
        // The directory probe can finish before any of the selected model has downloaded.
        self.0.lock().unwrap().reading_directory = true;
        let result = read();
        let mut s = self.0.lock().unwrap();
        s.reading_directory = false;
        s.total = None;
        s.bytes = 0;
        result
    }
    fn wait_ready(&self) -> Result<()> {
        loop {
            {
                let s = self.0.lock().unwrap();
                if s.cancel || s.switching {
                    return Err(CANCELLED.into());
                }
                if !s.paused {
                    return Ok(());
                }
            }
            thread::sleep(POLL);
        }
    }
    fn begin(&self, step: &'static str, bytes: u64, total: Option<u64>, connections: usize) {
        let mut s = self.0.lock().unwrap();
        s.downloading = true;
        if !s.paused {
            s.step = step;
        }
        s.bytes = bytes;
        s.speed = 0.0;
        s.total = total;
        s.connections = connections;
        s.restart = false;
    }
    fn stage(&self, step: &'static str, name: Option<&str>) -> Result<()> {
        let mut s = self.0.lock().unwrap();
        if s.cancel {
            return Err(CANCELLED.into());
        }
        if let Some(name) = name {
            s.name = name.to_owned();
        }
        s.step = step;
        s.downloading = false;
        s.paused = false;
        s.restart = false;
        Ok(())
    }
    pub fn finding(&self, name: &str) -> Result<()> {
        self.stage("Finding file…", Some(name))
    }
    pub fn unpacking(&self, name: &str) -> Result<()> {
        self.stage("Unpacking…", Some(name))
    }
    pub fn installing(&self) -> Result<()> {
        self.stage("Installing…", None)
    }

    pub fn failure_dialog(&self, ctx: &egui::Context) {
        let (name, reason, mirror) = {
            let s = self.0.lock().unwrap();
            let Some(reason) = s.failure.as_ref().filter(|_| !s.cancel && !s.switching) else {return};
            (s.name.clone(),reason.clone(),s.mirror)
        };
        let modal = crate::profile_modal(ctx,"download failed").show(ctx, |ui| {
            crate::profile_modal_size(ui);
            ui.heading("Download failed");
            ui.strong(name);
            ui.label(reason);
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                let retry = ui.add(crate::primary(ui,"Retry")).clicked();
                let change = mirror && ui.button("Try another server").clicked();
                (retry,change,ui.button("Cancel").clicked())
            }).inner
        });
        let mut s = self.0.lock().unwrap();
        let (retry,change,cancel) = modal.inner;
        if retry || change { s.switching = change; s.failure = None; }
        if cancel || modal.should_close() { s.cancel = true; }
    }

    pub fn show(&self, ui: &mut egui::Ui) -> bool {
        let mut s = self.0.lock().unwrap();
        if s.step.is_empty() {
            return false;
        }
        ui.ctx().request_repaint_after(POLL);
        if s.cancel {
            ui.label("Cancelling…");
            return true;
        }
        if s.step != "Installing…"
            && ui
                .button("Cancel")
                .on_hover_text("Discard this download")
                .clicked()
        {
            s.cancel = true;
        }
        if s.downloading && s.mirror && (s.failure.is_some() || s.paused || s.attempt_start.is_some_and(|t| t.elapsed() >= Duration::from_secs(5))) {
            if ui.button("Try another server").on_hover_text("Restart this file on another GameBanana server").clicked() {
                s.switching = true;
                s.paused = false;
            }
        }
        if s.downloading {
            let (action, hint) = if !s.paused {
                ("Pause", "Pause and resume while Lacrima stays open")
            } else if s.restart {
                (
                    "Retry",
                    "This server cannot resume safely. Download from the start.",
                )
            } else {
                ("Resume", "Continue this download")
            };
            if ui.button(action).on_hover_text(hint).clicked() {
                s.paused = !s.paused;
                s.step = if s.paused { "Paused" } else { "Connecting…" };
            }
            let mut details = format!("{}\n{}", s.name, amount(s.bytes as f64));
            let position = if let Some(total) = s.total.filter(|t| *t > 0) {
                details.push_str(&format!(" of {}", amount(total as f64)));
                format!("{}%", (100 * s.bytes / total).min(100))
            } else {
                amount(s.bytes as f64)
            };
            let text = if s.paused || s.step != "Downloading" {
                format!("{position}  ·  {}", s.step)
            } else {
                format!("{position}  ·  {}/s", amount(s.speed))
            };
            if s.connections > 1 && !s.paused {
                details.push_str(&format!("\n{} connections", s.connections));
            }
            ui.add(egui::Label::new(&text).truncate())
                .on_hover_text(format!("{details}\n{text}"));
        } else {
            ui.label(s.step);
        }
        if ui.available_width() >= 80.0 {
            ui.add(
                egui::Label::new(egui::RichText::new(&s.name).color(crate::colors(ui).muted))
                    .truncate(),
            )
            .on_hover_text(&s.name);
        }
        true
    }

    // Each operation owns its partial file. It is removed on cancel, success or app close.
    pub fn download(&self, url: &str, size: Option<u64>, limit: u64, dir: &Path) -> Result<()> {
        if !self.0.lock().unwrap().interactive {
            return self.attempt(url,size,limit,dir);
        }
        let mut current = url.to_owned();
        let mut used = std::collections::BTreeSet::new();
        let mut change = false;
        let mut known_address = None;
        loop {
            let attempt = tempfile::tempdir_in(dir)?;
            {
                let mut s = self.0.lock().unwrap();
                if s.cancel { return Err(CANCELLED.into()); }
                s.mirror = routes::file_id(url).is_some();
                s.switching = false;
                s.paused = false;
                s.failure = None;
                s.attempt_start = Some(Instant::now());
            }
            let result = (|| -> Result<()> {
                if change { current = routes::alternate(url, &mut used, known_address.as_deref())?; }
                self.attempt(&current,size,limit,attempt.path())
            })();
            if let Some(address) = routes::observed_address(attempt.path()) {
                known_address = Some(address);
            }
            let mut s = self.0.lock().unwrap();
            if s.cancel {return Err(CANCELLED.into());}
            if result.is_ok() && !s.switching {
                s.mirror = false;
                std::fs::rename(attempt.path().join("download"),dir.join("download"))?;
                return Ok(());
            }
            if !s.switching {
                s.failure = Some(result.unwrap_err().to_string());
                s.downloading = true;
            }
            drop(s);
            loop {
                let s = self.0.lock().unwrap();
                if s.cancel {return Err(CANCELLED.into());}
                if s.switching || s.failure.is_none() {change = s.switching; break;}
                drop(s);
                thread::sleep(POLL);
            }
        }
    }

    fn attempt(&self, url: &str, size: Option<u64>, limit: u64, dir: &Path) -> Result<()> {
        if !online::is_https(url) {
            return Err("Invalid download address.".into());
        }
        if size.is_some_and(|n| n > limit) {
            return Err("The download exceeds the size limit.".into());
        }
        if let Some(total) = size.filter(|n| *n >= parallel::MIN_SIZE) {
            self.begin("Connecting…", 0, size, 1);
            if parallel::download(self, url, total, dir)? {
                return self.stage("Checking file…", None);
            }
        }
        self.download_single(url, size, limit, dir)
    }

    fn download_single(&self, url: &str, size: Option<u64>, limit: u64, dir: &Path) -> Result<()> {
        let file = dir.join("download");
        let headers = dir.join("headers");
        let mut partial: Option<(u64, String, u64)> = None;
        let mut retried = false;
        let mut step = "Connecting…";
        loop {
            self.wait_ready()?;
            let mut cmd = online::curl_options(url, limit, 0);
            cmd.current_dir(dir).args([
                "--speed-limit",
                "1",
                "--speed-time",
                "60",
                "--no-buffer",
                "--dump-header",
                "headers",
                "--output",
                "download",
            ]);
            let (offset, total) = if let Some((bytes, tag, total)) = &partial {
                cmd.args([
                    "--continue-at",
                    &bytes.to_string(),
                    "--header",
                    &format!("If-Range: {tag}"),
                ]);
                (*bytes, Some(*total))
            } else {
                File::create(&file)?;
                (0, size)
            };
            File::create(&headers)?;
            self.begin(step, offset, total, 1);
            let mut child = cmd
                .arg("--")
                .arg(url)
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()?;
            let mut rate = Rate::new(offset);
            let mut got_headers = false;
            let result = (|| -> Result<_> {
                loop {
                    if let Some(status) = child.try_wait()? {
                        return Ok(Some(status));
                    }
                    // Read from an open handle. Windows can cache the directory entry's length.
                    let bytes = File::open(&file)?.metadata()?.len();
                    if bytes > limit {
                        return Err("The download exceeds the size limit.".into());
                    }
                    {
                        let mut s = self.0.lock().unwrap();
                        if s.cancel || s.switching || s.paused {
                            return Ok(None);
                        }
                        rate.update(&mut s, bytes);
                        if bytes > offset && !got_headers {
                            let h = Headers::read(&headers)?;
                            if matches!(h.status, 200 | 206) {
                                s.total = h.total().or(total);
                                got_headers = true;
                            }
                        }
                    }
                    thread::sleep(POLL);
                }
            })();
            if !matches!(result, Ok(Some(_))) {
                let _ = child.kill();
                child.wait()?;
            }
            let status = result?;
            if self.cancelled() {
                return Err(CANCELLED.into());
            }
            let bytes = File::open(&file)?.metadata()?.len();
            let h = Headers::read(&headers)?;
            if bytes > limit || h.total().is_some_and(|n| n > limit) {
                return Err("The download exceeds the size limit.".into());
            }
            // Never combine bytes from a changed file, an ignored range, or a different offset.
            let valid = match &partial {
                None => h.status == 200,
                Some((start, tag, total)) => {
                    h.status == 206
                        && h.range == Some((*start, *total - 1, *total))
                        && h.tag.as_ref() == Some(tag)
                }
            };
            let code = status.and_then(|s| s.code());
            if valid && code == Some(0) && bytes > 0 && h.total().is_none_or(|n| n == bytes) {
                if size.is_some_and(|expected| expected != bytes) {
                    return Err("The file size differs from the mod page. Refresh the listing and try again.".into());
                }
                {
                    let mut s = self.0.lock().unwrap();
                    s.bytes = bytes;
                    s.total = Some(bytes);
                }
                return self.stage("Checking file…", None);
            }
            if partial.is_some()
                && !valid
                && (matches!(h.status, 200 | 206 | 416) || code == Some(33))
            {
                partial = None;
                step = "Restarting…";
                continue;
            }
            if valid {
                partial = h
                    .total()
                    .filter(|n| bytes > 0 && bytes < *n)
                    .zip(h.tag)
                    .map(|(n, tag)| (bytes, tag, n));
            } else if bytes != offset {
                partial = None;
            }
            if status.is_none() {
                let mut s = self.0.lock().unwrap();
                s.bytes = bytes;
                s.restart = partial.is_none() && bytes > 0;
                retried = false;
                step = "Connecting…";
                continue;
            }
            let reason = match (h.status, code) {
                (429, _) => "Server busy",
                (408 | 500..=599, _) => "Server unavailable",
                (401 | 403, _) => return Err(format!(
                    "The file host denied access (HTTP {}). Open the mod page to check for another download.",
                    h.status
                ).into()),
                (400..=499, _) => {
                    return Err(format!(
                        "The mod host returned HTTP {}. Check the mod page for a new link.",
                        h.status
                    )
                    .into());
                }
                (_, Some(63)) => return Err("The download exceeds the size limit.".into()),
                (_, Some(23)) => {
                    return Err("Could not save the download. Check free disk space.".into());
                }
                (_, Some(28)) => "Connection stalled",
                (_, Some(5 | 6 | 7 | 18 | 35 | 52 | 55 | 56 | 92)) => "Connection lost",
                (_, Some(0)) => "Incomplete file",
                _ => {
                    return Err(format!(
                        "Download failed (curl {}). Check the mod host and your connection.",
                        code.unwrap_or(-1)
                    )
                    .into());
                }
            };
            if !retried && h.status != 429 {
                retried = true;
                step = "Reconnecting…";
                thread::sleep(Duration::from_millis(800));
                continue;
            }
            if self.0.lock().unwrap().interactive || Arc::strong_count(&self.0) == 1 {
                return Err(reason.into());
            }
            let mut s = self.0.lock().unwrap();
            s.step = reason;
            s.bytes = bytes;
            s.paused = true;
            s.restart = partial.is_none();
            step = "Connecting…";
            retried = false;
        }
    }
}

// curl writes a header block for each proxy hop and redirect. Only the final response counts.
#[derive(Default)]
struct Headers {
    status: u16,
    encoded: bool,
    length: Option<u64>,
    range: Option<(u64, u64, u64)>,
    tag: Option<String>,
}
impl Headers {
    fn total(&self) -> Option<u64> {
        match self.status {
            200 => self.length,
            206 => self.range.map(|(_, _, total)| total),
            _ => None,
        }
    }
    fn read(file: &Path) -> Result<Self> {
        let mut data = vec![];
        File::open(file)?
            .take(512 * 1024 + 1)
            .read_to_end(&mut data)?;
        if data.len() > 512 * 1024 {
            return Err("Oversized download headers.".into());
        }
        let mut h = Self::default();
        for line in String::from_utf8_lossy(&data).lines() {
            if line.starts_with("HTTP/") {
                h = Self::default();
                h.status = line
                    .split_whitespace()
                    .nth(1)
                    .and_then(|s| s.parse().ok())
                    .unwrap_or(0);
            } else if let Some((key, value)) = line.split_once(':') {
                let v = value.trim();
                if key.eq_ignore_ascii_case("Content-Length") {
                    h.length = v.parse().ok();
                } else if key.eq_ignore_ascii_case("Content-Encoding") {
                    h.encoded = !v.eq_ignore_ascii_case("identity");
                } else if key.eq_ignore_ascii_case("ETag")
                    && v.starts_with('"')
                    && v.ends_with('"')
                    && v.len() >= 2
                    && !v[1..v.len() - 1].contains('"')
                    && v.len() <= 256
                    && v.bytes().all(|c| c.is_ascii_graphic())
                {
                    h.tag = Some(v.to_owned());
                } else if key.eq_ignore_ascii_case("Content-Range") {
                    h.range = (|| {
                        let (span, total) = v.strip_prefix("bytes ")?.split_once('/')?;
                        let (start, end) = span.split_once('-')?;
                        let total = total.parse::<u64>().ok()?;
                        let end = end.parse::<u64>().ok()?;
                        let start = start.parse::<u64>().ok()?;
                        (start <= end && end < total).then_some((start, end, total))
                    })();
                }
            }
        }
        Ok(h)
    }
}
