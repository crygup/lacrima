use crate::{
    deadlock,
    discord_ipc::{Connection, Event},
    presence,
    vpk::Result,
};
use std::{
    env,
    ffi::{OsStr, OsString},
    fs::{self, File},
    io,
    os::windows::{
        ffi::OsStrExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
    process::Command,
    ptr, thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::System::{
    Registry::{HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_DWORD, RegGetValueW, RegSetKeyValueW},
    Threading::{CreateMutexW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE},
};
use windows_sys::core::{PCWSTR, w};

pub const SWITCH: &str = "--discord-launch";

pub fn data_dir() -> Result<PathBuf> {
    let base = PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("Windows did not set LOCALAPPDATA")?);
    let legacy = base.join("Deadlock Local");
    let current = base.join("lacrima");
    // Keep existing libraries and the game files they reference in place.
    Ok(if legacy.join("library.json").try_exists()? && !current.join("library.json").try_exists()? {
        legacy
    } else {
        current
    })
}

fn launch_command(exe: &Path) -> OsString {
    // Discord opens the protocol, then sends the join secret through ACTIVITY_JOIN.
    let mut cmd = OsString::from("\"");
    cmd.push(exe);
    cmd.push("\" ");
    cmd.push(SWITCH);
    cmd
}

pub fn register() -> Result<()> {
    let protocol = format!(r"Software\Classes\discord-{}", crate::presence::APP);
    let command = launch_command(&env::current_exe()?);
    for (subkey, name, value) in [
        (
            format!(r"{protocol}\shell\open\command"),
            "",
            command.as_os_str(),
        ),
        (
            protocol.clone(),
            "",
            OsStr::new("URL:Deadlock Discord invite"),
        ),
        (protocol, "URL Protocol", OsStr::new("")),
    ] {
        let wide = |s: &OsStr| s.encode_wide().chain(Some(0)).collect::<Vec<u16>>();
        let key = wide(OsStr::new(&subkey));
        let name = wide(OsStr::new(name));
        let data = wide(value);
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        };
        if status != 0 {
            return Err(io::Error::from_raw_os_error(status as i32).into());
        }
    }
    Ok(())
}

fn helper_name(pid: u32) -> Vec<u16> {
    format!(r"Local\Crygup.DiscordStatus.{pid}")
        .encode_utf16()
        .chain(Some(0))
        .collect()
}

pub fn mark_helper(pid: u32) -> Option<OwnedHandle> {
    let handle = unsafe { CreateMutexW(ptr::null(), 0, helper_name(pid).as_ptr()) };
    (!handle.is_null()).then(|| unsafe { OwnedHandle::from_raw_handle(handle) })
}

fn helper_running(pid: u32) -> bool {
    let handle = unsafe { OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, 0, helper_name(pid).as_ptr()) };
    if handle.is_null() {
        return false;
    }
    drop(unsafe { OwnedHandle::from_raw_handle(handle) });
    true
}

pub(crate) fn active_steam_account() -> Option<u32> {
    let pid = steam_state_value(w!("pid"))?;
    if pid == 0 || deadlock::processes().ok()?.steam != Some(pid) { return None; }
    steam_state_value(w!("ActiveUser")).filter(|&id| id != 0)
}

fn steam_state_value(name: PCWSTR) -> Option<u32> {
    let mut value = 0u32;
    let mut bytes = size_of::<u32>() as u32;
    let result = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Valve\\Steam\\ActiveProcess"),
            name,
            RRF_RT_REG_DWORD,
            ptr::null_mut(),
            (&raw mut value).cast(),
            &mut bytes,
        )
    };
    (result == 0).then_some(value)
}

fn wait_for_steam(steam: &Path, mut pid: Option<u32>) -> Result<()> {
    if pid.is_none() {
        Command::new(steam.join("steam.exe"))
            .spawn()
            .map_err(|e| format!("Could not start Steam. {e}"))?;
    }
    let start = Instant::now();
    loop {
        if pid.is_some()
            && pid == steam_state_value(w!("pid"))
            && steam_state_value(w!("ActiveUser")).is_some_and(|id| id != 0)
        {
            return Ok(());
        }
        if start.elapsed() >= Duration::from_secs(90) {
            return Err("Steam did not report a signed-in account in time. Sign in to Steam and accept the Discord invite again.".into());
        }
        thread::sleep(Duration::from_millis(500));
        pid = deadlock::processes()?.steam;
    }
}

pub fn run(root: &Path) -> Result<()> {
    let running = deadlock::processes()?;
    if let Some(pid) = running.game {
        // A second click during startup can reach the handler before the helper has started.
        for _ in 0..10 {
            if helper_running(pid) {
                return Ok(());
            }
            thread::sleep(Duration::from_millis(100));
        }
        return Err("The open Deadlock session has no Discord Status helper. Launch a modded session with Discord Status enabled to join from Discord.".into());
    }
    // The GUI holds app.lock. Its atomic library saves also allow this read-only launcher.
    let library = deadlock::read_library(File::open(root.join("library.json"))?)?;
    let profile = library.profile();
    if !deadlock::uses_status(root, &profile.mods) {
        return Err("Discord Status is disabled or missing from the active profile.".into());
    }
    let steam = deadlock::steam_root().ok_or("Could not locate Steam.")?;
    let install = library
        .install.clone()
        .filter(|p| deadlock::valid_install(p))
        .or_else(|| deadlock::detect(&steam))
        .ok_or("Could not locate Deadlock.")?;
    let guard = deadlock::launch_lock(root)?;
    // Keep the same RPC connection from the click through sign-in and game startup.
    let mut ipc = Connection::connect(presence::APP).ok();
    let mut early_secret = None;
    let session = thread::scope(|scope| -> Result<_> {
        let worker = scope.spawn(|| {
            wait_for_steam(&steam, running.steam)?;
            deadlock::start_game_locked(root, &steam, &install, profile, true)
        });
        let mut retry = Instant::now() + Duration::from_secs(3);
        while !worker.is_finished() {
            if ipc.is_none() && Instant::now() >= retry {
                ipc = Connection::connect(presence::APP).ok();
                retry = Instant::now() + Duration::from_secs(3);
            }
            if let Some(conn) = ipc.as_mut() {
                match conn.poll() {
                    Ok(events) => {
                        for event in events {
                            if let Event::Join(secret) = event
                                && presence::invite_code(&secret).is_some()
                            {
                                early_secret = Some(secret);
                            }
                        }
                    }
                    Err(_) => ipc = None,
                }
            }
            thread::sleep(Duration::from_millis(100));
        }
        worker
            .join()
            .map_err(|_| "Could not finish starting Deadlock.")?
    })?;
    let (pid, log) = session.ok_or("The launched session has no Discord Status helper.")?;
    let _session = mark_helper(pid);
    drop(guard);
    presence::run_connected(pid, &log, ipc, early_secret);
    Ok(())
}

pub fn log_error(root: &Path, error: &dyn std::fmt::Display) {
    let _ = fs::create_dir_all(root);
    let _ = fs::write(
        root.join("discord-launch.log"),
        format!(
            "{} {error}\n",
            chrono::DateTime::<chrono::Utc>::from(std::time::SystemTime::now()).to_rfc3339()
        ),
    );
}
