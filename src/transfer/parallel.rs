use super::{CANCELLED, Headers, POLL, Progress, Rate};
use crate::{online, vpk::Result};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    process::{Child, ExitStatus, Stdio},
    sync::Arc,
    thread,
};

pub(super) const MIN_SIZE: u64 = 16 * 1024 * 1024;
const PARTS: usize = 4;

struct Worker(Child);

impl Drop for Worker {
    fn drop(&mut self) {
        if !matches!(self.0.try_wait(), Ok(Some(_))) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

fn matches_range(h: &Headers, start: u64, end: u64, total: u64, tag: &str) -> bool {
    h.status == 206
        && !h.encoded
        && h.range == Some((start, end - 1, total))
        && h.length.is_none_or(|n| n == end - start)
        && h.tag.as_deref() == Some(tag)
}

fn server_busy(progress: &Progress) -> Result<()> {
    if Arc::strong_count(&progress.0) == 1 {
        return Err("Server busy".into());
    }
    let mut s = progress.0.lock().unwrap();
    s.step = "Server busy";
    s.paused = true;
    s.restart = true;
    Ok(())
}

// Resolve the mirror once. Every part must come from that URL and the same file version.
fn probe(
    progress: &Progress,
    url: &str,
    total: u64,
    work: &Path,
) -> Result<Option<(String, String)>> {
    let headers = work.join("probe-headers");
    let mut retried = false;
    loop {
        progress.wait_ready()?;
        File::create(&headers)?;
        let probe_byte = File::create(work.join("probe-byte"))?;
        let mut cmd = online::curl_options(url, 1, 12);
        cmd.current_dir(work)
            .args([
                "--range",
                "0-0",
                "--header",
                "Accept-Encoding: identity",
                "--dump-header",
                "probe-headers",
                "--output",
                "probe-byte",
                "--write-out",
                "%{url_effective}",
                "--",
                url,
            ])
            .stdout(File::create(work.join("mirror"))?)
            .stderr(Stdio::null());
        let mut child = Worker(cmd.spawn()?);
        loop {
            if progress.cancelled() {
                return Err(CANCELLED.into());
            }
            if progress.0.lock().unwrap().paused {
                break;
            }
            if probe_byte.metadata()?.len() > 1 {
                return Ok(None);
            }
            if let Some(status) = child.0.try_wait()? {
                let h = Headers::read(&headers)?;
                if h.status == 429 {
                    server_busy(progress)?;
                    return Ok(None);
                }
                // A temporary connection failure gives no answer about range support.
                if !retried
                    && (matches!(
                        status.code(),
                        Some(5 | 6 | 7 | 18 | 28 | 35 | 52 | 55 | 56 | 92)
                    ) || matches!(h.status, 408 | 500..=599))
                {
                    retried = true;
                    progress.begin("Reconnecting…", 0, Some(total), 1);
                    break;
                }
                let Some(tag) = h.tag.as_deref() else {
                    return Ok(None);
                };
                if !status.success()
                    || probe_byte.metadata()?.len() != 1
                    || !matches_range(&h, 0, 1, total, tag)
                {
                    return Ok(None);
                }
                let mut mirror = String::new();
                File::open(work.join("mirror"))?
                    .take(8193)
                    .read_to_string(&mut mirror)?;
                return Ok((mirror.len() <= 8192 && online::is_https(&mirror))
                    .then(|| (mirror, tag.to_owned())));
            }
            thread::sleep(POLL);
        }
    }
}

struct Part {
    start: u64,
    end: u64,
    path: PathBuf,
    headers: PathBuf,
    file: File,
}

struct Request {
    index: usize,
    saved: u64,
    child: Worker,
    status: Option<ExitStatus>,
}

impl Part {
    fn len(&self) -> io::Result<u64> {
        Ok(self.file.metadata()?.len())
    }

    fn request(&self, mirror: &str, tag: &str, saved: u64) -> Result<Worker> {
        File::create(&self.headers)?;
        let first = self.start + saved;
        let mut cmd = online::curl_options(mirror, self.end - first, 0);
        cmd.args([
            "--max-redirs",
            "0",
            "--speed-limit",
            "1",
            "--speed-time",
            "60",
            "--no-buffer",
            "--header",
            "Accept-Encoding: identity",
            "--header",
        ])
        .arg(format!("If-Range: {tag}"))
        .arg("--range")
        .arg(format!("{first}-{}", self.end - 1))
        .arg("--dump-header")
        .arg(self.headers.file_name().unwrap())
        .current_dir(self.path.parent().unwrap())
        .args(["--", mirror])
        .stdout(OpenOptions::new().append(true).open(&self.path)?)
        .stderr(Stdio::null());
        Ok(Worker(cmd.spawn()?))
    }
}

enum Round {
    Complete,
    Resume,
    Retry,
    Single,
}

fn fetch_parts(
    progress: &Progress,
    parts: &[Part],
    mirror: &str,
    tag: &str,
    total: u64,
    completed: u64,
    transfer_size: u64,
) -> Result<Round> {
    // Small preview ranges can finish within a normal UI poll interval.
    let poll = if transfer_size < total {
        std::time::Duration::from_millis(32)
    } else {
        POLL
    };
    let mut requests = Vec::with_capacity(PARTS);
    let mut received = 0;
    for (index, part) in parts.iter().enumerate() {
        let saved = part.len()?;
        received += saved;
        if saved < part.end - part.start {
            requests.push(Request {
                index,
                saved,
                child: part.request(mirror, tag, saved)?,
                status: None,
            });
        }
    }
    progress.begin(
        "Connecting…",
        completed + received,
        Some(transfer_size),
        requests.len(),
    );
    let mut rate = Rate::new(completed + received);
    loop {
        for req in &mut requests {
            if req.status.is_none() {
                req.status = req.child.0.try_wait()?;
            }
        }
        let active = requests.iter().filter(|r| r.status.is_none()).count();
        let mut bytes = 0;
        for part in parts {
            let len = part.len()?;
            if len > part.end - part.start {
                return Ok(Round::Single);
            }
            bytes += len;
        }
        let mut s = progress.0.lock().unwrap();
        if s.cancel || s.switching {
            return Err(CANCELLED.into());
        }
        if s.paused {
            break;
        }
        s.connections = active;
        rate.update(&mut s, completed + bytes);
        drop(s);
        if active == 0
            || requests
                .iter()
                .any(|r| r.status.is_some_and(|s| !s.success()))
        {
            break;
        }
        thread::sleep(poll);
    }

    // Keep a partial response only if the server confirmed its offset, end and version.
    let mut retry = false;
    for Request {
        index,
        saved,
        child,
        status,
    } in requests
    {
        drop(child);
        let part = &parts[index];
        let len = part.len()?;
        let h = Headers::read(&part.headers)?;
        if h.status == 429 {
            server_busy(progress)?;
            return Ok(Round::Single);
        }
        if status.and_then(|s| s.code()) == Some(23) {
            return Err("Could not save the download. Check free disk space.".into());
        }
        let valid = matches_range(&h, part.start + saved, part.end, total, tag);
        if len > part.end - part.start || !valid {
            part.file.set_len(saved)?;
            if len > saved || matches!(h.status, 200 | 206 | 300..=599) && status.is_some() {
                return Ok(Round::Single);
            }
        }
        retry |= status.is_some_and(|s| !s.success())
            || (status.is_some() && len < part.end - part.start);
    }
    let bytes = parts.iter().map(Part::len).sum::<io::Result<u64>>()?;
    progress.0.lock().unwrap().bytes = completed + bytes;
    Ok(
        if bytes == parts.iter().map(|p| p.end - p.start).sum::<u64>() {
            Round::Complete
        } else if retry {
            Round::Retry
        } else {
            Round::Resume
        },
    )
}

// Preview files use the same mirror checks and pause/resume support as installs.
pub(crate) struct RangeSource {
    mirror: String,
    tag: String,
    pub size: u64,
}

impl RangeSource {
    pub(crate) fn open(progress: &Progress, url: &str, size: u64, dir: &Path) -> Result<Self> {
        progress.begin("Connecting…", 0, None, 1);
        let (mirror, tag) =
            probe(progress, url, size, dir)?.ok_or("No matching byte-range response")?;
        Ok(Self { mirror, tag, size })
    }
    pub(crate) fn fetch(
        &self,
        progress: &Progress,
        spans: &[(u64, u64)],
        dir: &Path,
    ) -> Result<Vec<PathBuf>> {
        let amount: u64 = spans.iter().map(|(_, length)| length).sum();
        progress.begin("Connecting…", 0, Some(amount), 1);
        if spans.iter().any(|(start, length)| {
            *length == 0 || start.checked_add(*length).is_none_or(|end| end > self.size)
        }) {
            return Err("Invalid preview range".into());
        }
        let mut completed = 0;
        let mut paths = Vec::with_capacity(spans.len());
        for batch in spans.chunks(PARTS) {
            let mut parts = Vec::with_capacity(batch.len());
            for &(start, length) in batch {
                let i = paths.len();
                let path = dir.join(format!("span-{i}"));
                parts.push(Part {
                    start,
                    end: start + length,
                    headers: dir.join(format!("span-{i}.headers")),
                    file: File::create_new(&path)?,
                    path: path.clone(),
                });
                paths.push(path);
            }
            let mut retried = false;
            loop {
                progress.wait_ready()?;
                match fetch_parts(
                    progress,
                    &parts,
                    &self.mirror,
                    &self.tag,
                    self.size,
                    completed,
                    amount,
                )? {
                    Round::Complete => break,
                    Round::Resume => retried = false,
                    Round::Retry if !retried => retried = true,
                    _ => return Err("Preview range unavailable".into()),
                }
            }
            completed += batch.iter().map(|(_, n)| n).sum::<u64>();
        }
        progress.stage("Preparing preview…", None)?;
        Ok(paths)
    }
}

pub(super) fn download(progress: &Progress, url: &str, total: u64, dir: &Path) -> Result<bool> {
    let work = tempfile::tempdir_in(dir)?;
    let Some((mirror, tag)) = probe(progress, url, total, work.path())? else {
        return Ok(false);
    };
    let mut parts = Vec::with_capacity(PARTS);
    for i in 0..PARTS {
        let path = work.path().join(format!("part-{i}"));
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(&path)?;
        // Use half-open ranges so the last byte is present even when the size is uneven.
        parts.push(Part {
            start: total * i as u64 / PARTS as u64,
            end: total * (i + 1) as u64 / PARTS as u64,
            headers: work.path().join(format!("headers-{i}")),
            file,
            path,
        });
    }
    let mut retried = false;
    loop {
        progress.wait_ready()?;
        match fetch_parts(progress, &parts, &mirror, &tag, total, 0, total)? {
            Round::Complete => break,
            Round::Resume => retried = false,
            Round::Retry if !retried => retried = true,
            Round::Retry | Round::Single => return Ok(false),
        }
    }
    progress.wait_ready()?;
    progress.stage("Finishing download…", None)?;
    // Append in order and release each file after it is copied. Publish only a complete archive.
    let first = parts[0].path.clone();
    let mut output = OpenOptions::new().append(true).open(&first)?;
    let mut buf = [0u8; 64 * 1024];
    for part in parts.into_iter().skip(1) {
        drop(part.file);
        let mut input = File::open(&part.path)?;
        loop {
            if progress.cancelled() {
                return Err(CANCELLED.into());
            }
            let n = input.read(&mut buf)?;
            if n == 0 {
                break;
            }
            output.write_all(&buf[..n])?;
        }
        drop(input);
        fs::remove_file(&part.path)?;
    }
    drop(output);
    fs::rename(first, dir.join("download"))?;
    Ok(true)
}
