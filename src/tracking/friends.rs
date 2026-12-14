use super::{Preferences, dir, read, save};
use crate::{invite_launch, vpk::Result};
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeSet,
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

#[derive(Clone, Default, Deserialize, Serialize)]
struct Endpoint {
    port: u16,
    token: String,
}

impl Endpoint {
    fn valid(&self) -> bool {
        self.port > 1024
            && self.token.len() == 32
            && self.token.bytes().all(|b| b.is_ascii_hexdigit())
    }
}

pub(crate) fn launch_endpoint(root: &Path) -> Option<String> {
    let owner = invite_launch::active_steam_account()?;
    let folder = dir(root, owner);
    if !read::<Preferences>(&folder.join("preferences.json"))
        .ok()?
        .enabled
    {
        return None;
    }
    let ep: Endpoint = read(&folder.join("game-bridge.json")).ok()?;
    ep.valid()
        .then(|| format!("http://127.0.0.1:{}/{}", ep.port, ep.token))
}

type Friends = BTreeSet<u32>;
#[derive(Clone, Default)]
pub(super) struct Roster(Arc<Mutex<Option<(Instant, Friends)>>>);

impl Roster {
    pub fn current(&self) -> Friends {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .filter(|(at, _)| at.elapsed() < Duration::from_secs(150))
            .map(|(_, ids)| ids.clone())
            .unwrap_or_default()
    }

    pub fn listen(folder: &Path, owner: u32) -> Result<Self> {
        let path = folder.join("game-bridge.json");
        let mut ep: Endpoint = read(&path).unwrap_or_default();
        let listener = if ep.valid() {
            TcpListener::bind((Ipv4Addr::LOCALHOST, ep.port))
                .or_else(|_| TcpListener::bind((Ipv4Addr::LOCALHOST, 0)))?
        } else {
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes).map_err(|e| e.to_string())?;
            ep.token = format!("{:032x}", u128::from_be_bytes(bytes));
            TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        };
        ep.port = listener.local_addr()?.port();
        save(&path, &ep)?;
        let roster = Self::default();
        let shared = roster.clone();
        let prefs_path = folder.join("preferences.json");
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                if invite_launch::active_steam_account() != Some(owner)
                    || !read::<Preferences>(&prefs_path).is_ok_and(|p| p.enabled)
                    || crate::account::tracking_session().is_empty()
                {
                    continue;
                }
                let _ = shared.receive(stream, &ep);
            }
        });
        Ok(roster)
    }

    fn receive(&self, mut stream: TcpStream, ep: &Endpoint) -> std::io::Result<()> {
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        stream.set_write_timeout(Some(Duration::from_secs(1)))?;
        let mut request = String::new();
        BufReader::new((&stream).take(24_576)).read_line(&mut request)?;
        if !request.ends_with("\r\n") {
            return Ok(());
        }
        let Some(path) = request
            .strip_prefix("GET /")
            .and_then(|s| s.split_once(" HTTP/1."))
            .and_then(|(path, _)| path.strip_prefix(&ep.token))
            .and_then(|s| s.split_once('?'))
            .map(|(p, _)| p)
        else {
            return Ok(());
        };
        if let Some(raw) = path
            .strip_prefix("/roster/")
            .and_then(|s| s.strip_suffix(".png"))
        {
            let mut ids = Friends::new();
            for item in raw.split('.').filter(|_| !raw.is_empty()) {
                let Ok(id) = u32::from_str_radix(item, 36) else {
                    return Ok(());
                };
                if id == 0 || !ids.insert(id) || ids.len() > 2500 {
                    return Ok(());
                }
            }
            *self.0.lock().unwrap() = Some((Instant::now(), ids));
        } else if path != "/ready.png" {
            return Ok(());
        }
        const PNG: &[u8] = include_bytes!("ready.png");
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n",
            PNG.len()
        )?;
        stream.write_all(PNG)
    }
}
