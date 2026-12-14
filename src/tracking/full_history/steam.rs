use crate::{deadlock, invite_launch, vpk::Result};
use libloading::Library;
use std::{
    collections::BTreeSet,
    ffi::c_void,
    path::Path,
    time::{Duration, Instant},
};

type Handle = *mut c_void;
// Valve's public ISteamGameCoordinator001 interface, in SDK declaration order.
#[repr(C)]
struct Coordinator {
    send: unsafe extern "system" fn(Handle, u32, *const u8, u32) -> i32,
    available: unsafe extern "system" fn(Handle, *mut u32) -> bool,
    read: unsafe extern "system" fn(Handle, *mut u32, *mut u8, u32, *mut u32) -> i32,
}
pub(super) struct Steam {
    dll: Library,
    gc: Handle,
    owner: u32,
    job: u64,
    callbacks: unsafe extern "C" fn(),
    shutdown: unsafe extern "C" fn(),
}
impl Drop for Steam {
    fn drop(&mut self) {
        unsafe { (self.shutdown)() };
    }
}
impl Steam {
    pub fn connect(install: &Path, owner: u32) -> Result<Self> {
        let path = install
            .join("game/bin/win64/steam_api64.dll")
            .canonicalize()?;
        // Verify the tested SDK before loading native code from a configurable installation.
        use sha2::{Digest, Sha256};
        if std::fs::metadata(&path)?.len() > 4 << 20
            || format!("{:x}", Sha256::digest(std::fs::read(&path)?))
                != "2a785780af426dfc5c809087d100db8d4ff41a1e1a2956ad5473689e77e3c863"
        {
            return Err("This build of the Deadlock Steam library has not been verified.".into());
        }
        unsafe {
            let dll: Library =
                libloading::os::windows::Library::load_with_flags(path, 0x800)?.into();
            let init = dll.get::<unsafe extern "C" fn(*mut u8) -> i32>(b"SteamAPI_InitFlat\0")?;
            let shutdown = *dll.get(b"SteamAPI_Shutdown\0")?;
            let callbacks = *dll.get(b"SteamAPI_RunCallbacks\0")?;
            let mut error = [0u8; 1024];
            if init(error.as_mut_ptr()) != 0 {
                return Err("Steam is unavailable.".into());
            }
            let mut client = Self {
                dll,
                gc: std::ptr::null_mut(),
                owner,
                job: 1,
                callbacks,
                shutdown,
            };
            let user = client.interface(b"SteamAPI_SteamUser_v023\0")?;
            let steam_id =
                client.dll.get::<unsafe extern "C" fn(Handle) -> u64>(
                    b"SteamAPI_ISteamUser_GetSteamID\0",
                )?(user);
            if steam_id != 76561197960265728 + u64::from(owner) {
                return Err("Steam account changed.".into());
            }
            let handle = client
                .dll
                .get::<unsafe extern "C" fn() -> i32>(b"SteamAPI_GetHSteamUser\0")?(
            );
            client.gc = client
                .dll
                .get::<unsafe extern "C" fn(i32, *const i8) -> Handle>(
                    b"SteamInternal_FindOrCreateUserInterface\0",
                )?(handle, c"SteamGameCoordinator001".as_ptr());
            if client.gc.is_null() {
                return Err("Deadlock match service unavailable.".into());
            }
            Ok(client)
        }
    }
    unsafe fn interface(&self, name: &[u8]) -> Result<Handle> {
        let p = unsafe { self.dll.get::<unsafe extern "C" fn() -> Handle>(name)?() };
        if p.is_null() {
            Err("Steam interface unavailable.".into())
        } else {
            Ok(p)
        }
    }
    pub fn friends(&self) -> Result<BTreeSet<u32>> {
        unsafe {
            let f = self.interface(b"SteamAPI_SteamFriends_v018\0")?;
            let count = self.dll.get::<unsafe extern "C" fn(Handle, i32) -> i32>(
                b"SteamAPI_ISteamFriends_GetFriendCount\0",
            )?(f, 4);
            if !(0..=2500).contains(&count) {
                return Err("Steam friends unavailable.".into());
            }
            let get = self
                .dll
                .get::<unsafe extern "C" fn(Handle, i32, i32) -> u64>(
                    b"SteamAPI_ISteamFriends_GetFriendByIndex\0",
                )?;
            Ok((0..count)
                .filter_map(|i| get(f, i, 4).checked_sub(76561197960265728)?.try_into().ok())
                .filter(|&n| n != 0)
                .collect())
        }
    }
    pub fn request(&mut self, kind: u32, expected: u32, body: &[u8]) -> Result<Vec<u8>> {
        const PROTO: u32 = 1 << 31;
        let gc = unsafe { &**(self.gc as *const *const Coordinator) };
        self.job += 1;
        let mut msg = (kind | PROTO).to_le_bytes().to_vec();
        let header = if kind == 4006 {
            vec![]
        } else {
            let mut h = vec![0x51];
            h.extend(self.job.to_le_bytes());
            h
        };
        msg.extend((header.len() as u32).to_le_bytes());
        msg.extend(header);
        msg.extend(body);
        let start = Instant::now();
        let mut send = Instant::now();
        let mut checked = None;
        loop {
            if checked.is_none_or(|t: Instant| t.elapsed() >= Duration::from_millis(250)) {
                if deadlock::processes()?.game.is_some()
                    || invite_launch::active_steam_account() != Some(self.owner)
                {
                    return Err(std::io::Error::from(std::io::ErrorKind::Interrupted).into());
                }
                checked = Some(Instant::now());
            }
            if Instant::now() >= send {
                if unsafe { (gc.send)(self.gc, kind | PROTO, msg.as_ptr(), msg.len() as u32) } != 0
                {
                    return Err("Steam could not send the history request.".into());
                }
                send = Instant::now() + Duration::from_secs(if kind == 4006 { 8 } else { 60 });
            }
            unsafe { (self.callbacks)() };
            let mut n = 0;
            if unsafe { (gc.available)(self.gc, &mut n) } {
                if n > 4 << 20 {
                    return Err("Unexpected match reply size.".into());
                }
                let mut buf = vec![0; n as usize];
                let mut ty = 0;
                if unsafe { (gc.read)(self.gc, &mut ty, buf.as_mut_ptr(), n, &mut n) } == 0
                    && ty == expected | PROTO
                {
                    buf.truncate(n as usize);
                    if buf.len() < 8 || u32::from_le_bytes(buf[..4].try_into()?) != ty {
                        return Err("Invalid match reply.".into());
                    }
                    let off = 8 + u32::from_le_bytes(buf[4..8].try_into()?) as usize;
                    let h = buf.get(8..off).ok_or("Invalid match header.")?;
                    use prost::Message;
                    #[derive(Message)]
                    struct ReplyHeader {
                        #[prost(fixed64, optional, tag = "11")]
                        target: Option<u64>,
                    }
                    if expected == 4004 || ReplyHeader::decode(h)?.target == Some(self.job) {
                        return Ok(buf[off..].to_vec());
                    }
                }
            }
            if start.elapsed() > Duration::from_secs(if kind == 4006 { 32 } else { 20 }) {
                return Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "Deadlock did not return a match reply.").into());
            }
            std::thread::sleep(Duration::from_millis(125));
        }
    }
}
