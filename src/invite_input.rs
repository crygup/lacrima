use std::io;
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::{
        Input::KeyboardAndMouse::{MAPVK_VK_TO_VSC, MapVirtualKeyW, VK_F13, VK_RETURN},
        WindowsAndMessaging::{
            EnumWindows, FLASHW_TRAY, FLASHWINFO, FlashWindowEx, GW_OWNER, GetClassNameW,
            GetClientRect, GetForegroundWindow, GetWindow, GetWindowThreadProcessId, IsIconic,
            IsWindowVisible, PostMessageW, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
            WM_CHAR, WM_KEYDOWN, WM_KEYUP,
        },
    },
};

struct WindowSearch {
    pid: u32,
    main: HWND,
    area: i64,
}

unsafe extern "system" fn find_game_window(hwnd: HWND, context: LPARAM) -> i32 {
    let search = unsafe { &mut *(context as *mut WindowSearch) };
    let mut pid = 0;
    let mut rect = Default::default();
    let mut class = [0u16; 32];
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == search.pid
            && IsWindowVisible(hwnd) != 0
            && GetClassNameW(hwnd, class.as_mut_ptr(), class.len() as i32) == 7
            && class[..7].iter().copied().eq("SDL_app".encode_utf16())
            && GetWindow(hwnd, GW_OWNER).is_null()
            && GetClientRect(hwnd, &mut rect) != 0
        {
            let area = i64::from(rect.right - rect.left) * i64::from(rect.bottom - rect.top);
            if search.main.is_null() || area > search.area {
                search.main = hwnd;
                search.area = area;
            }
        }
    }
    1
}

fn await_foreground(
    focus_requested: Option<&mut bool>,
    is_ready: impl Fn() -> bool,
    activate: impl FnOnce() -> bool,
    flash: impl FnOnce(),
) -> io::Result<()> {
    if is_ready() {
        return Ok(());
    }
    if let Some(requested) = focus_requested
        && !std::mem::replace(requested, true)
    {
        let allowed = activate();
        if is_ready() {
            return Ok(());
        }
        if !allowed {
            flash();
        }
    }
    Err(io::Error::new(
        io::ErrorKind::WouldBlock,
        "Waiting for the Deadlock window to have focus",
    ))
}

fn window(pid: u32, focus_requested: Option<&mut bool>) -> io::Result<HWND> {
    let mut search = WindowSearch {
        pid,
        main: std::ptr::null_mut(),
        area: 0,
    };
    unsafe {
        EnumWindows(
            Some(find_game_window),
            (&mut search as *mut WindowSearch) as LPARAM,
        );
    }
    let hwnd = search.main;
    if hwnd.is_null() {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "Waiting for the Deadlock window",
        ));
    }
    await_foreground(
        focus_requested,
        || unsafe { IsIconic(hwnd) == 0 && GetForegroundWindow() == hwnd },
        || unsafe {
            if IsIconic(hwnd) != 0 {
                ShowWindowAsync(hwnd, SW_RESTORE);
            }
            SetForegroundWindow(hwnd) != 0
        },
        || unsafe {
            FlashWindowEx(&FLASHWINFO {
                cbSize: std::mem::size_of::<FLASHWINFO>() as u32,
                hwnd,
                dwFlags: FLASHW_TRAY,
                uCount: 3,
                dwTimeout: 0,
            });
        },
    )?;
    Ok(hwnd)
}

fn post(hwnd: HWND, pid: u32, msg: u32, key: usize, lparam: LPARAM) -> io::Result<()> {
    let mut actual_pid = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, &mut actual_pid);
    }
    if actual_pid != pid || unsafe { GetForegroundWindow() } != hwnd {
        return Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "Deadlock window changed",
        ));
    }
    if unsafe { PostMessageW(hwnd, msg, key, lparam) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn key_pair(
    mut send: impl FnMut(u32, usize, LPARAM) -> io::Result<()>,
    key: u16,
) -> io::Result<()> {
    let scan = unsafe { MapVirtualKeyW(u32::from(key), MAPVK_VK_TO_VSC) } & 0xff;
    let down = (scan << 16) | 1;
    send(WM_KEYDOWN, usize::from(key), down as LPARAM)?;
    send(WM_KEYUP, usize::from(key), (down | 0xc000_0000) as LPARAM)
}

/// The caller must first confirm a live invite and a ready Hideout HUD.
pub fn request_entry(pid: u32, focus_requested: &mut bool) -> io::Result<()> {
    let hwnd = window(pid, Some(focus_requested))?;
    key_pair(|msg, key, lp| post(hwnd, pid, msg, key, lp), VK_F13)
}

fn code_input(
    code: &str,
    mut send: impl FnMut(u32, usize, LPARAM) -> io::Result<()>,
) -> io::Result<()> {
    if code.len() != 5
        || !code
            .bytes()
            .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Invalid Deadlock party code",
        ));
    }
    for ch in code.bytes() {
        send(WM_CHAR, usize::from(ch), 1)?;
    }
    Ok(())
}

/// Only call immediately after the mod reports focus on the native party-code entry.
pub fn type_code(pid: u32, code: &str) -> io::Result<()> {
    let hwnd = window(pid, None)?;
    code_input(code, |msg, key, lp| post(hwnd, pid, msg, key, lp))
}

/// The native entry must confirm focus and receipt of the complete code before submitting.
pub fn submit(pid: u32) -> io::Result<()> {
    let hwnd = window(pid, None)?;
    key_pair(|msg, key, lp| post(hwnd, pid, msg, key, lp), VK_RETURN)
}

pub(crate) fn open_chat(pid: u32, key: u16, modifier: Option<u16>) -> io::Result<()> {
    let hwnd = window(pid, None)?;
    let send = |msg, key, lp| post(hwnd, pid, msg, key, lp);
    if let Some(m) = modifier {
        let scan = unsafe { MapVirtualKeyW(u32::from(m), MAPVK_VK_TO_VSC) } & 0xff;
        let down = (scan << 16) | 1;
        send(WM_KEYDOWN, usize::from(m), down as LPARAM)?;
        let result = key_pair(send, key);
        send(WM_KEYUP, usize::from(m), (down | 0xc000_0000) as LPARAM)?;
        result
    } else {
        key_pair(send, key)
    }
}
