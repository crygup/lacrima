use crate::{deadlock, invite_launch, online, uninstall, vpk::Result};
use base64::{Engine, engine::general_purpose::STANDARD};
use std::{
    env, fs,
    os::windows::ffi::OsStringExt,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use windows_sys::{
    Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_SZ, RegGetValueW},
    core::w,
};

fn registered_exe() -> Option<PathBuf> {
    let mut buffer = vec![0u16; 32768];
    let mut size = (buffer.len() * 2) as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Lacrima"),
            w!("DisplayIcon"),
            RRF_RT_REG_SZ,
            std::ptr::null_mut(),
            buffer.as_mut_ptr().cast(),
            &mut size,
        )
    };
    (result == 0 && size >= 2).then(|| {
        PathBuf::from(std::ffi::OsString::from_wide(
            &buffer[..size as usize / 2 - 1],
        ))
    })
}

fn setup_command() -> Command {
    let script: Vec<u8> = include_str!("install.ps1")
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut cmd = online::system_tool(r"WindowsPowerShell\v1.0\powershell.exe");
    cmd.args([
        "-NoProfile",
        "-NoLogo",
        "-NonInteractive",
        "-OutputFormat",
        "Text",
        "-EncodedCommand",
    ])
    .arg(STANDARD.encode(script))
    .env_remove("PSModulePath");
    cmd
}

fn checked(output: Output) -> Result<Output> {
    if !output.status.success() {
        return Err(String::from_utf8_lossy(&output.stderr)
            .trim()
            .to_owned()
            .into());
    }
    Ok(output)
}

pub(super) fn verify_update(path: &Path) -> Result<()> {
    if env!("LACRIMA_BUILD_VERSION") != "Development build" {
        let output = setup_command()
            .env("LAC_SETUP_SOURCE", env::current_exe()?)
            .env("LAC_SETUP_CHECK", path)
            .output()?;
        checked(output)?;
    }
    Ok(())
}

fn setup() -> Result<bool> {
    if env!("LACRIMA_BUILD_VERSION") == "Development build" {
        return Ok(false);
    }
    let exe = env::current_exe()?;
    let arg = env::args_os().nth(1);
    let root = invite_launch::data_dir()?;
    if arg.as_deref() == Some("--uninstall".as_ref()) {
        if uninstall::confirm(&root) {
            let (_lock, library) = deadlock::open_library(&root)?;
            uninstall::schedule(&root, library.install.as_deref())?;
        }
        return Ok(true);
    }
    let updated = arg.as_deref() == Some("--updated".as_ref());
    let installed = registered_exe();
    if !updated && installed.as_deref() == Some(exe.as_path()) {
        return Ok(false);
    }

    // Use the same lock as the running app. Upgrades must wait for unsaved profile edits.
    fs::create_dir_all(&root)?;
    let lock = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(false)
        .open(root.join("app.lock"))?;
    lock.try_lock()
        .map_err(|_| "Close Lacrima, then open the download again to finish installation.")?;
    let output = setup_command()
        .env_remove("LAC_SETUP_CHECK")
        .env("LAC_SETUP_SOURCE", &exe)
        .env(
            "LAC_SETUP_PROTOCOL",
            format!("discord-{}", crate::presence::APP),
        )
        .output()?;
    let output = checked(output)?;
    let target = PathBuf::from(String::from_utf8(output.stdout)?);
    if !target.is_absolute() || registered_exe().as_ref() != Some(&target) {
        return Err("Windows could not register the Lacrima installation.".into());
    }
    drop(lock);
    if target == exe {
        return Ok(false);
    }
    Command::new(&target)
        .current_dir(target.parent().unwrap())
        .args(env::args_os().skip(1))
        .spawn()?;
    Ok(true)
}

pub(super) fn run() -> bool {
    match setup() {
        Ok(handled) => handled,
        Err(error) => {
            rfd::MessageDialog::new()
                .set_title("Lacrima setup")
                .set_description(error.to_string())
                .set_level(rfd::MessageLevel::Error)
                .show();
            true
        }
    }
}
