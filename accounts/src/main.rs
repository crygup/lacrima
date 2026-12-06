mod model;
use model::*;
use rusqlite::{Connection, OptionalExtension, params};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
    process::{Command, Stdio},
    time::{SystemTime, UNIX_EPOCH},
};
use tiny_http::{Header, Request, Response, Server};

const STEAM: &str = "https://steamcommunity.com/openid/login";
const NS: &str = "http://specs.openid.net/auth/2.0";
const SELECT: &str = "http://specs.openid.net/auth/2.0/identifier_select";
type Fields = BTreeMap<String, String>;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
type Reply = Response<std::io::Cursor<Vec<u8>>>;
fn header(k: &str, v: &str) -> Header {
    Header::from_bytes(k, v).unwrap()
}
fn err(status: u16, msg: &str) -> Reply {
    Response::from_string(msg).with_status_code(status)
}
fn see(url: &str) -> Reply {
    Response::from_string("")
        .with_status_code(303)
        .with_header(header("Location", url))
}
fn json(value: impl serde::Serialize) -> Result<Reply> {
    Ok(Response::from_data(serde_json::to_vec(&value)?)
        .with_header(header("Content-Type", "application/json")))
}
fn params_str<'a>(kv: impl IntoIterator<Item = (&'a str, &'a str)>) -> String {
    form_urlencoded::Serializer::new(String::new())
        .extend_pairs(kv)
        .finish()
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64
}
fn random() -> Result<String> {
    let mut b = [0u8; 32];
    std::fs::File::open("/dev/urandom")?.read_exact(&mut b)?;
    Ok(format!("{:x}", Sha256::digest(b)))
}
fn hash(s: &str) -> String {
    format!("{:x}", Sha256::digest(s.as_bytes()))
}
fn init(db: &Connection) -> Result<()> {
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA secure_delete=ON;
    CREATE TABLE IF NOT EXISTS flow(state TEXT PRIMARY KEY,browser TEXT,k TEXT,port INTEGER,expires INTEGER);
    CREATE TABLE IF NOT EXISTS tickets(ticket TEXT PRIMARY KEY,k TEXT,steam TEXT,expires INTEGER);
    CREATE TABLE IF NOT EXISTS sessions(token TEXT PRIMARY KEY,steam TEXT,expires INTEGER);
    CREATE TABLE IF NOT EXISTS saves(steam TEXT PRIMARY KEY,revision INTEGER,stamp INTEGER,data TEXT);")?;
    Ok(())
}
fn callback(state: &str) -> String {
    format!("{URL}callback?state={state}")
}
fn field<'a>(map: &'a Fields, k: &str) -> &'a str {
    map.get(k).map_or("", String::as_str)
}
fn claim<'a>(f: &'a Fields, state: &str) -> Option<&'a str> {
    let get = |k: &str| field(f, k);
    if get("openid.ns") != NS
        || get("openid.mode") != "id_res"
        || get("openid.op_endpoint") != STEAM
        || get("openid.return_to") != callback(state)
        || get("openid.identity") != get("openid.claimed_id")
        || get("openid.sig").is_empty()
        || get("openid.assoc_handle").is_empty()
    {
        return None;
    }
    let signed = get("openid.signed");
    for name in [
        "op_endpoint",
        "claimed_id",
        "identity",
        "return_to",
        "response_nonce",
        "assoc_handle",
    ] {
        if !signed.split(',').any(|n| n == name) {
            return None;
        }
    }
    let nonce = get("openid.response_nonce");
    let t = chrono::DateTime::parse_from_rfc3339(nonce.get(..20)?)
        .ok()?
        .timestamp();
    if (now() - t).abs() > 600 || nonce.len() <= 20 {
        return None;
    }
    let id = get("openid.claimed_id").strip_prefix("https://steamcommunity.com/openid/id/")?;
    (id.len() == 17 && id.bytes().all(|b| b.is_ascii_digit())).then_some(id)
}
fn verify(mut f: Fields) -> Result<bool> {
    f.remove("state");
    f.insert("openid.mode".into(), "check_authentication".into());
    let body = params_str(f.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let mut child = Command::new("/usr/bin/curl")
        .args([
            "-qfsS",
            "--max-time",
            "10",
            "--max-filesize",
            "4096",
            "--data-binary",
            "@-",
            STEAM,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    child.stdin.take().unwrap().write_all(body.as_bytes())?;
    let output = child.wait_with_output()?;
    Ok(output.status.success()
        && std::str::from_utf8(&output.stdout)?
            .lines()
            .any(|s| s == "is_valid:true"))
}
fn read_account(db: &Connection, steam: &str) -> Result<Account> {
    let (revision, saved, raw): (i64, i64, Option<String>) = db
        .query_row(
            "SELECT revision,stamp,data FROM saves WHERE steam=?",
            [steam],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .optional()?
        .unwrap_or_default();
    let data = raw.map(|s| serde_json::from_str(&s)).transpose()?;
    Ok(Account {
        steam: steam.into(),
        saved,
        backup: Save { revision, data },
    })
}
fn account_reply(mut account: Account, client: u8) -> Result<Reply> {
    if let Some(data) = &mut account.backup.data {
        if client < 4 {
            data.folder_styles.clear();
        }
        if client < 3 {
            data.bookmark_folders = Default::default();
            if data.theme.custom() {
                data.theme = Theme::Dark;
            }
        }
    }
    json(account)
}

fn save(db: &mut Connection, steam: &str, mut v: Save, client: u8) -> Result<Reply> {
    if v.data.as_ref().is_some_and(|d| !d.valid()) {
        return Ok(err(400, "Invalid profile."));
    }
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let rev: i64 = tx
        .query_row("SELECT revision FROM saves WHERE steam=?", [steam], |r| {
            r.get(0)
        })
        .optional()?
        .unwrap_or(0);
    if rev != v.revision {
        return Ok(err(409, "Account changed. Refresh before saving."));
    }
    if let Some(next) = &mut v.data
        && (client < 4 || next.version == 1)
        && let Some(prev) = read_account(&tx, steam)?.backup.data
    {
        if next.version < prev.version {
            return Ok(err(400, "Update the manager before saving."));
        }
        // Older clients can edit bookmarks without erasing their folders.
        if client < 3 {
            next.bookmark_folders = prev.bookmark_folders;
            next.bookmark_folders.retain_bookmarks(&next.bookmarks);
            if next.theme == Theme::Dark && prev.theme.custom() {
                next.theme = prev.theme;
            }
        }
        if client < 4 {
            next.folder_styles = next.bookmark_folders.paths.values()
                .filter_map(|id| {
                    let key = id.to_string();
                    prev.folder_styles.get(&key).map(|style| (key, *style))
                })
                .collect();
        }
    }
    let data = v.data.as_ref().map(serde_json::to_string).transpose()?;
    if data.as_ref().is_some_and(|s| s.len() > LIMIT) {
        return Ok(err(413, "Too much profile data."));
    }
    let saved = now();
    tx.execute(
        "INSERT OR REPLACE INTO saves VALUES(?,?,?,?)",
        params![steam, rev + 1, saved, data],
    )?;
    tx.commit()?;
    account_reply(Account {
        steam: steam.into(),
        saved,
        backup: Save {
            revision: rev + 1,
            data: v.data,
        },
    }, client)
}
fn redeem(db: &mut Connection, code: &str, secret: &str) -> Result<Reply> {
    let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
    let identity: Option<String> = tx
        .query_row(
            "DELETE FROM tickets WHERE ticket=? AND k=? AND expires>? RETURNING steam",
            params![hash(code), hash(secret), now()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(steam) = identity else {
        return Ok(err(401, "Sign in again."));
    };
    let token = random()?;
    tx.execute(
        "INSERT INTO sessions VALUES(?,?,?)",
        params![hash(&token), steam, now() + 30 * 86400],
    )?;
    tx.commit()?;
    json(token)
}
fn handle(req: &mut Request, db: &mut Connection) -> Result<Reply> {
    let invalid = || err(400, "Invalid request. Start again in the manager.");
    let url = req.url().to_string();
    let (path, query) = url.split_once('?').unwrap_or((&url, ""));
    let mut f = Fields::new();
    for (k, v) in form_urlencoded::parse(query.as_bytes()) {
        if k.chars().chain(v.chars()).any(char::is_control)
            || f.insert(k.into_owned(), v.into_owned()).is_some()
        {
            return Ok(invalid());
        }
    }
    let method = req.method().as_str().to_owned();
    let h = |key: &'static str| {
        req.headers()
            .iter()
            .find(|h| h.field.equiv(key))
            .map_or("", |h| h.value.as_str())
    };
    match (method.as_str(), path) {
        ("GET", "/account/login") => {
            let k = field(&f, "key");
            let port = field(&f, "port").parse::<u16>().unwrap_or(0);
            if !key(k) || port < 1024 {
                return Ok(invalid());
            }
            let state = random()?;
            let browser = random()?;
            db.execute("DELETE FROM flow WHERE expires<=?", [now()])?;
            db.execute("DELETE FROM tickets WHERE expires<=?", [now()])?;
            db.execute("DELETE FROM sessions WHERE expires<=?", [now()])?;
            db.execute(
                "INSERT INTO flow VALUES(?,?,?,?,?)",
                params![state, hash(&browser), k, port, now() + 600],
            )?;
            let query = params_str([
                ("openid.mode", "checkid_setup"),
                ("openid.ns", NS),
                ("openid.identity", SELECT),
                ("openid.claimed_id", SELECT),
                ("openid.realm", "https://lacrima.crygup.com/"),
                ("openid.return_to", &callback(&state)),
            ]);
            Ok(see(&format!("{STEAM}?{query}")).with_header(header(
                "Set-Cookie",
                &format!(
                    "__Host-deadlock={browser}; Secure; HttpOnly; SameSite=Lax; Path=/; Max-Age=600"
                ),
            )))
        }
        ("GET", "/account/callback") => {
            let state = field(&f, "state");
            let cookie = h("Cookie")
                .split(';')
                .find_map(|s| s.trim().strip_prefix("__Host-deadlock="))
                .unwrap_or("");
            if !key(cookie)
                || !key(state)
                || f.keys().any(|s| {
                    !matches!(
                        s.as_str(),
                        "state"
                            | "openid.ns"
                            | "openid.mode"
                            | "openid.op_endpoint"
                            | "openid.identity"
                            | "openid.claimed_id"
                            | "openid.return_to"
                            | "openid.response_nonce"
                            | "openid.sig"
                            | "openid.assoc_handle"
                            | "openid.signed"
                            | "openid.invalidate_handle"
                    )
                })
            {
                return Ok(invalid());
            }
            let flow: Option<(String, u16)> = db
                .query_row(
                    "DELETE FROM flow WHERE state=? AND browser=? AND expires>? RETURNING k,port",
                    params![state, hash(cookie), now()],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .optional()?;
            let Some((k, port)) = flow else {
                return Ok(invalid());
            };
            if field(&f, "openid.mode") == "cancel" {
                return Ok(see(&format!("http://127.0.0.1:{port}/{k}/cancel")));
            }
            let Some(steam) = claim(&f, state).map(str::to_owned) else {
                return Ok(invalid());
            };
            if !verify(f)? {
                return Ok(invalid());
            }
            let code = random()?;
            db.execute(
                "INSERT INTO tickets VALUES(?,?,?,?)",
                params![hash(&code), k, steam, now() + 90],
            )?;
            Ok(see(&format!("http://127.0.0.1:{port}/{k}/{code}")))
        }
        ("POST", "/account/token") => {
            let Ok([code, secret]) =
                serde_json::from_reader::<_, [String; 2]>(req.as_reader().take(256))
            else {
                return Ok(invalid());
            };
            if !key(&code) || !key(&secret) {
                return Ok(invalid());
            }
            redeem(db, &code, &secret)
        }
        ("GET" | "PUT", "/account/data") | ("POST", "/account/logout") => {
            let token = h("Authorization").strip_prefix("Bearer ").unwrap_or("");
            if !key(token) {
                return Ok(err(401, "Sign in with Steam."));
            }
            let digest = hash(token);
            let steam: Option<String> = db
                .query_row(
                    "SELECT steam FROM sessions WHERE token=? AND expires>?",
                    params![digest, now()],
                    |r| r.get(0),
                )
                .optional()?;
            let Some(steam) = steam else {
                return Ok(err(401, "Sign in again."));
            };
            if path.ends_with("logout") {
                db.execute("DELETE FROM sessions WHERE token=?", [&digest])?;
                return json(true);
            }
            let client = h("X-Lacrima-Account").parse::<u8>().unwrap_or_default();
            if method == "GET" {
                return account_reply(read_account(db, &steam)?, client);
            }
            let mut raw = Vec::new();
            req.as_reader()
                .take(LIMIT as u64 + 1)
                .read_to_end(&mut raw)?;
            if raw.len() > LIMIT {
                return Ok(err(413, "Too much profile data."));
            }
            let Ok(v) = serde_json::from_slice(&raw) else {
                return Ok(invalid());
            };
            save(db, &steam, v, client)
        }
        _ => Ok(err(404, "Not found.")),
    }
}
fn main() -> Result<()> {
    let server = Server::http("127.0.0.1:18652").map_err(|e| e.to_string())?;
    let path = "accounts.sqlite";
    init(&Connection::open(path)?)?;
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let server = &server;
            scope.spawn(move || {
                let mut db = Connection::open(path).expect("Open database");
                db.execute_batch("PRAGMA secure_delete=ON; PRAGMA max_page_count=524288")
                    .unwrap();
                for mut req in server.incoming_requests() {
                    let reply =
                        handle(&mut req, &mut db).unwrap_or_else(|_| err(503, "Try again later."));
                    let _ = req.respond(
                        reply
                            .with_header(header("Cache-Control", "private, no-store"))
                            .with_header(header("Referrer-Policy", "no-referrer")),
                    );
                }
            });
        }
    });
    Ok(())
}
