use crate::{online, vpk::Result};
use std::collections::BTreeSet;

pub(super) fn file_id(url: &str) -> Option<u64> {
    url.strip_prefix("https://gamebanana.com/dl/")?
        .parse::<u64>()
        .ok()
        .filter(|n| *n > 0)
}

fn cache_host(host: &str) -> bool {
    host.strip_prefix("filecache")
        .is_some_and(|n| !n.is_empty() && n.len() <= 5 && n.bytes().all(|c| c.is_ascii_digit()))
}

pub(super) fn observed_address(dir: &std::path::Path) -> Option<String> {
    fn official(url: &str) -> bool {
        url.strip_prefix("https://")
            .and_then(|s| s.split_once('/'))
            .and_then(|(h, _)| h.strip_suffix(".gamebanana.com"))
            .is_some_and(cache_host)
    }
    let probe = std::fs::read_to_string(dir.join("mirror")).ok();
    if let Some(link) = probe.as_deref().map(str::trim).filter(|s| official(s)) {
        return Some(link.to_owned());
    }
    let headers = std::fs::read_to_string(dir.join("headers")).ok()?;
    headers
        .lines()
        .rev()
        .filter_map(|line| line.split_once(':'))
        .filter(|(k, _)| k.eq_ignore_ascii_case("location"))
        .map(|(_, v)| v.trim())
        .find(|v| official(v))
        .map(str::to_owned)
}

pub(super) fn alternate(
    url: &str,
    used: &mut BTreeSet<String>,
    known: Option<&str>,
) -> Result<String> {
    file_id(url).ok_or("This source has one download server.")?;
    let resolved;
    let effective = if let Some(known) = known {
        known
    } else {
        let head = online::curl_options(url, 1024 * 1024 * 1024, 12)
            .args([
                "--head",
                "--no-fail",
                "--output",
                "NUL",
                "--write-out",
                "%{url_effective}",
                "--",
                url,
            ])
            .output()?;
        resolved = String::from_utf8(head.stdout)?;
        resolved.trim()
    };
    let (host, path) = effective
        .strip_prefix("https://")
        .and_then(|s| s.split_once('/'))
        .ok_or("GameBanana did not return a file address.")?;
    let server = host
        .strip_suffix(".gamebanana.com")
        .filter(|s| *s == "files" || cache_host(s))
        .ok_or("GameBanana did not return a file server.")?;
    if path.is_empty() || path.starts_with('/') {
        return Err("Invalid GameBanana file path.".into());
    }
    used.insert(server.into());
    let rows: serde_json::Value =
        online::json("https://gamebanana.com/apiv11/Util/Fileservers", &[])?;
    let server = rows["_aRecords"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|v| v["_sState"] == "up")
        .filter_map(|v| v["_sDomain"].as_str())
        .find(|s| cache_host(s) && !used.contains(*s))
        .ok_or("No more GameBanana servers are available for this file.")?;
    used.insert(server.to_owned());
    Ok(format!("https://{server}.gamebanana.com/{path}"))
}
