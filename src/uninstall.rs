use crate::{deadlock, online, vpk::Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{env, path::Path, process::Stdio};

pub(super) fn confirm(root: &Path) -> bool {
    let name = if root.ends_with("lacrima-test") { "Lacrima Testing" } else { "Lacrima" };
    rfd::MessageDialog::new()
        .set_title(format!("Uninstall {name}?"))
        .set_description(format!("This permanently removes {name} from this PC, including its local profiles, installed mods, modpacks, settings, cache, and saved sign-in. Steam, Deadlock, and your cloud data are kept."))
        .set_level(rfd::MessageLevel::Warning)
        .set_buttons(rfd::MessageButtons::YesNo)
        .show() == rfd::MessageDialogResult::Yes
}

pub(super) fn schedule(root: &Path, install: Option<&Path>) -> Result<()> {
    if deadlock::processes()?.game.is_some() {
        return Err("Close Deadlock before uninstalling Lacrima.".into());
    }
    if install.is_some_and(|p| p.starts_with(root)) {
        return Err("Move the Deadlock installation outside the Lacrima data folder before uninstalling.".into());
    }
    let app = if root.ends_with("lacrima-test") { "lacrima-test" } else { "lacrima" };
    let exe = env::current_exe()?;
    let storage = eframe::storage_dir(app).ok_or("Could not find the Windows settings folder.")?;
    let runtime = install.filter(|p| p.is_dir())
        .map(|p| deadlock::runtime_path(root, p)).transpose()?
        .filter(|p| !p.starts_with(root));
    let script: Vec<u8> = include_str!("uninstall.ps1").encode_utf16()
        .flat_map(u16::to_le_bytes).collect();
    let mut cmd = online::system_tool(r"WindowsPowerShell\v1.0\powershell.exe");
    cmd.args(["-NoLogo", "-NoProfile", "-NonInteractive", "-EncodedCommand"])
        .arg(STANDARD.encode(script))
        .env_remove("PSModulePath")
        .current_dir(env::temp_dir())
        .env("LAC_REMOVE_PARENT", std::process::id().to_string())
        .env("LAC_REMOVE_APP", app)
        .env("LAC_REMOVE_EXE", &exe)
        .env("LAC_REMOVE_ROOT", root)
        .env("LAC_REMOVE_UI", storage)
        .env("LAC_REMOVE_RUNTIME", runtime.as_deref().unwrap_or(Path::new("")))
        .env("LAC_REMOVE_COMMON", install.and_then(Path::parent).unwrap_or(Path::new("")))
        .env("LAC_REMOVE_PROTOCOL", format!("discord-{}", crate::presence::APP))
        .stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    let mut helper = cmd.spawn()?;
    if !crate::account::forget_local_sign_in() {
        let _ = helper.kill();
        let _ = helper.wait();
        return Err("Windows could not remove the saved Lacrima sign-in.".into());
    }
    Ok(())
}
