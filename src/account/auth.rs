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
    let mut config = String::new();
    if !token.is_empty() {
        if !key(token) {
            return Err(EXPIRED.into());
        }
        config.push_str(&format!("header = \"Authorization: Bearer {token}\"\n"));
    }
    if let Some(body) = body {
        if body.len() > LIMIT {
            return Err("The saved profile list exceeds 1 MiB.".into());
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
            &format!("{URL}{path}"),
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
        b"200" => serde_json::from_slice(data).map_err(|_| "Invalid account response.".into()),
        b"401" => Err(EXPIRED.into()),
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
