use crate::{cloud::*, online::system_tool};
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    process::Stdio,
    sync::mpsc::{Receiver, RecvTimeoutError},
    time::{Duration, Instant},
};
use windows_sys::Win32::Security::Credentials::*;

// Keep the local Credential Manager key so existing Steam sessions survive the site move.
const TARGET: *const u16 = windows_sys::w!("deadlock.crygup.com/manager");
pub const EXPIRED: &str = "Sign in with Steam again.";

pub fn remembered() -> String {
    let mut cred = std::ptr::null_mut();
    unsafe {
        if CredReadW(TARGET, CRED_TYPE_GENERIC, 0, &mut cred) == 0 {
            return String::new();
        }
        let mut token = String::new();
        if (*cred).CredentialBlobSize == 64 {
            let bytes = std::slice::from_raw_parts((*cred).CredentialBlob, 64);
            if bytes.iter().all(u8::is_ascii_hexdigit) {
                token = String::from_utf8_lossy(bytes).into_owned();
            }
        }
        CredFree(cred.cast());
        token
    }
}

pub fn remember(token: &str) -> bool {
    unsafe {
        if token.is_empty() {
            return CredDeleteW(TARGET, CRED_TYPE_GENERIC, 0) != 0
                || std::io::Error::last_os_error().raw_os_error() == Some(1168);
        }
        let cred = CREDENTIALW {
            Type: CRED_TYPE_GENERIC,
            Persist: CRED_PERSIST_LOCAL_MACHINE,
            TargetName: TARGET.cast_mut(),
            CredentialBlob: token.as_ptr().cast_mut(),
            CredentialBlobSize: token.len() as u32,
            ..std::mem::zeroed()
        };
        CredWriteW(&cred, 0) != 0
    }
}

// Keep credentials off the command line and out of temporary files.
pub fn request<T: serde::de::DeserializeOwned>(
    method: &str,
    path: &str,
    token: &str,
    body: Option<String>,
) -> Result<T, String> {
    request_url(method, &format!("{URL}{path}"), token, body)
}

pub(crate) fn submit_reference(body: String) -> Result<serde_json::Value, String> {
    tracker_request("reference", body)
}

pub(crate) fn tracker_request(route: &str, body: String) -> Result<serde_json::Value, String> {
    if !matches!(route, "reference" | "privacy" | "lookup") {
        return Err("Unknown stats request.".into());
    }
    let token = remembered();
    if token.is_empty() { return Err(EXPIRED.into()); }
    const APP: &str = "https://lacrima.crygup.com/api/app/stats";
    struct Grant { session: [u8; 32], value: String, refresh: Instant }
    static GRANT: std::sync::Mutex<Option<Grant>> = std::sync::Mutex::new(None);
    let session: [u8; 32] = Sha256::digest(token.as_bytes()).into();
    for attempt in 0..2 {
        let grant = {
            let mut entry = GRANT.lock().map_err(|_| "Could not open the stats session.")?;
            if let Some(g) = entry.as_ref().filter(|g| g.session == session && g.refresh > Instant::now()) {
                g.value.clone()
            } else {
                let data: serde_json::Value = request_url("POST", &format!("{APP}/session"), &token, Some("{}".into()))?;
                let grant = data["grant"].as_str().filter(|g| g.len() == 72 && g.bytes().all(|b| b.is_ascii_hexdigit()))
                    .ok_or("Invalid stats session.")?.to_owned();
                *entry = Some(Grant { session, value: grant.clone(), refresh: Instant::now() + Duration::from_secs(840) });
                grant
            }
        };
        let result = request_with_grant("POST", &format!("{APP}/{route}"), &token, Some(body.clone()), Some(&grant));
        if attempt == 0 && result.as_ref().is_err_and(|err| err == RENEW_STATS) {
            let mut entry = GRANT.lock().map_err(|_| "Could not renew the stats session.")?;
            if entry.as_ref().is_some_and(|g| g.value == grant) { *entry = None; }
            continue;
        }
        return result;
    }
    Err(RENEW_STATS.into())
}
const RENEW_STATS: &str = "Renew the Lacrima stats session.";

pub(crate) fn pack_request(method: &str, path: &str, signed: bool, body: Option<String>) -> Result<serde_json::Value, String> {
    let token = if signed { remembered() } else { String::new() };
    if signed && token.is_empty() { return Err(EXPIRED.into()); }
    request_url(method, &format!("https://lacrima.crygup.com/api/modpacks{path}"), &token, body)
}

fn request_url<T: serde::de::DeserializeOwned>(
    method: &str, url: &str, token: &str, body: Option<String>,
) -> Result<T, String> {
    request_with_grant(method, url, token, body, None)
}

fn request_with_grant<T: serde::de::DeserializeOwned>(
    method: &str, url: &str, token: &str, body: Option<String>, grant: Option<&str>,
) -> Result<T, String> {
    let packs = url.starts_with("https://lacrima.crygup.com/api/modpacks");
    let limit = if packs { 2 * 1024 * 1024 } else { LIMIT };
    let mut config = String::new();
    if !token.is_empty() {
        if !key(token) {
            return Err(EXPIRED.into());
        }
        config.push_str(&format!("header = \"Authorization: Bearer {token}\"\n"));
    }
    if let Some(grant) = grant {
        config.push_str(&format!("header = \"X-Lacrima-Stats: {grant}\"\n"));
    }
    if let Some(body) = body {
        if body.len() > limit {
            return Err(format!("The request exceeds {} MiB.", limit / (1024 * 1024)));
        }
        config.push_str(&format!(
            "data-binary = {}\n",
            serde_json::to_string(&body).unwrap()
        ));
    }
    let network = || "Could not reach lacrima.crygup.com. Try again.".to_string();
    let mut cmd = system_tool("curl.exe")
        .args([
            "-q",
            "--silent",
            "--proto",
            "=https",
            "--max-time",
            "30",
            "--max-filesize",
            "2097152",
            "--config",
            "-",
            "--header",
            "Content-Type: application/json",
            "--header",
            "X-Lacrima-Account: 4",
            "--write-out",
            "%{http_code}",
            "-X",
            method,
            url,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|_| network())?;
    let sent = cmd.stdin.take().unwrap().write_all(config.as_bytes());
    let out = cmd.wait_with_output().map_err(|_| network())?;
    if sent.is_err() || !out.status.success() || out.stdout.len() < 3 {
        return Err(network());
    }
    let (data, status) = out.stdout.split_at(out.stdout.len() - 3);
    match status {
        b"200" | b"201" => serde_json::from_slice(data).map_err(|_| "Invalid account response.".into()),
        b"401" => Err(EXPIRED.into()),
        b"412" if grant.is_some() => Err(RENEW_STATS.into()),
        b"403" if url.contains("/api/app/stats/") => {
            let message = serde_json::from_slice::<serde_json::Value>(data).ok();
            if message.as_ref().and_then(|m| m["error"].as_str()) == Some("Stat tracking is paused after deletion.") {
                Err("Stat tracking is paused after deletion.".into())
            } else {
                Err("This Steam account does not have access to the private tracker.".into())
            }
        }
        b"409" if packs && method == "POST" && serde_json::from_slice::<serde_json::Value>(data)
            .is_ok_and(|v| v["pack"].is_object()) =>
            serde_json::from_slice(data).map_err(|_| "Invalid modpack response.".into()),
        _ if packs => Err(serde_json::from_slice::<serde_json::Value>(data).ok()
            .and_then(|v| v["error"].as_str().map(str::to_owned))
            .unwrap_or_else(|| format!("Modpack request failed (HTTP {}).", String::from_utf8_lossy(status)))),
        b"409" => Err(
            "Another device changed the account copy. Refresh and review it before saving.".into(),
        ),
        b"429" => Err("Too many requests. Try again in a minute.".into()),
        _ => Err(format!(
            "Account request failed (HTTP {}).",
            String::from_utf8_lossy(status)
        )),
    }
}
pub fn sign_in(ctx: &eframe::egui::Context, cancel: Receiver<()>) -> Result<String, String> {
    let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    listener.set_nonblocking(true).map_err(|e| e.to_string())?;
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
    let secret = format!("{:x}", Sha256::digest(bytes));
    let digest = format!("{:x}", Sha256::digest(secret.as_bytes()));
    ctx.open_url(eframe::egui::OpenUrl::new_tab(format!(
        "{URL}login?key={digest}&port={port}"
    )));
    ctx.request_repaint();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(600) {
        if !matches!(
            cancel.recv_timeout(Duration::from_millis(150)),
            Err(RecvTimeoutError::Timeout)
        ) {
            return Err("Sign-in cancelled.".into());
        }
        let Ok((mut stream, _)) = listener.accept() else {
            continue;
        };
        stream.set_nonblocking(false).map_err(|e| e.to_string())?;
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        let mut line = String::new();
        if BufReader::new((&stream).take(1024))
            .read_line(&mut line)
            .is_err()
        {
            continue;
        }
        let Some(code) = line
            .strip_prefix(&format!("GET /{digest}/"))
            .and_then(|s| s.split_once(' '))
            .map(|p| p.0)
        else {
            continue;
        };
        if code != "cancel" && !key(code) {
            continue;
        }
        let _=stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nContent-Security-Policy: default-src 'none'; style-src 'unsafe-inline'\r\nConnection: close\r\n\r\n<!doctype html><title>lacrima</title><body style='margin:0;background:#161821;color:#fff1d9;display:grid;place-items:center;height:100vh;font:24px system-ui'>Return to lacrima. You can close this tab.</body>");
        drop(stream);
        if code == "cancel" {
            return Err("Sign-in cancelled.".into());
        }
        let token: String = request(
            "POST",
            "token",
            "",
            Some(serde_json::to_string(&[code, &secret]).unwrap()),
        )?;
        return if key(&token) {
            Ok(token)
        } else {
            Err(EXPIRED.into())
        };
    }
    Err("Sign-in expired. Try again.".into())
}
