use crate::vpk::Result;
use std::{fs, io::Write, path::Path};

// Deadlock separates party permissions from other allies, but has no friends-only voice group.
pub(super) fn stage(addons: &Path, on: impl Fn(&str) -> bool) -> Result<()> {
    if !on("mute_friends") {
        return Ok(());
    }
    let mut blocked = Vec::new();
    for (setting, ally, party) in [
        (
            "mute_ally_voice",
            "citadel_allow_ally_voice",
            "citadel_allow_party_voice",
        ),
        (
            "mute_ally_pings",
            "citadel_allow_ally_pings",
            "citadel_allow_party_pings",
        ),
    ] {
        if on(setting) {
            blocked.push(ally);
            if on("mute_party") {
                blocked.push(party);
            }
        }
    }
    if blocked.is_empty() {
        return Ok(());
    }
    // prepare() supplies the private runtime cfg directory copied from the base game.
    let citadel = addons.parent().ok_or("Missing runtime game directory.")?;
    let cfg = citadel.join("cfg");
    fs::create_dir_all(&cfg)?;
    if cfg.canonicalize()? != citadel.canonicalize()?.join("cfg") {
        return Err("Cannot change chat permissions outside the runtime.".into());
    }
    let path = cfg.join("machine_convars.vcfg");
    let original = match fs::read_to_string(&path) {
        Ok(value) => value,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            "\"config\"\n{\n\t\"convars\"\n\t{\n\t}\n}\n".into()
        }
        Err(e) => return Err(e.into()),
    };
    let replacement = disable_permissions(&original, blocked)?;
    if original != replacement {
        let mut file = tempfile::NamedTempFile::new_in(cfg)?;
        file.write_all(replacement.as_bytes())?;
        file.persist(path)?;
    }
    Ok(())
}

fn disable_permissions(input: &str, blocked: Vec<&str>) -> Result<String> {
    let eol = if input.contains("\r\n") { "\r\n" } else { "\n" };
    let mut output = String::with_capacity(input.len());
    let mut present = Vec::new();
    let mut in_convars = false;
    let mut complete = false;
    for line in input.split_inclusive('\n') {
        let trimmed = line.trim();
        if in_convars && trimmed == "}" {
            for key in &blocked {
                if !present.contains(key) {
                    output.push_str(&format!("\t\t\"{key}\"\t\t\"false\"{eol}"));
                }
            }
            in_convars = false;
            complete = true;
        }
        if in_convars
            && let Some((key, suffix)) = line
                .trim_start()
                .strip_prefix('"')
                .and_then(|s| s.split_once('"'))
            && let Some(key) = blocked.iter().copied().find(|&candidate| candidate == key)
        {
            let value = suffix
                .trim_start()
                .strip_prefix('"')
                .and_then(|s| s.split_once('"').map(|(v, _)| v))
                .ok_or("Cannot read a chat permission in the runtime settings.")?;
            present.push(key);
            if !matches!(value, "false" | "0") {
                let start = line.len() - suffix.trim_start().len() + 1;
                output.push_str(&line[..start]);
                output.push_str("false");
                output.push_str(&line[start + value.len()..]);
                continue;
            }
        }
        output.push_str(line);
        if trimmed == "\"convars\"" {
            in_convars = true;
        }
    }
    if !complete {
        return Err("Cannot read the convars section in the runtime settings.".into());
    }
    Ok(output)
}
