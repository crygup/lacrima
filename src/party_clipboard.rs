use std::{ptr, slice};
use windows_sys::Win32::{
    System::{
        DataExchange::{
            CloseClipboard, GetClipboardData, GetClipboardOwner, GetClipboardSequenceNumber,
            OpenClipboard,
        },
        Memory::{GlobalLock, GlobalSize, GlobalUnlock},
    },
    UI::WindowsAndMessaging::GetWindowThreadProcessId,
};

const CF_UNICODETEXT: u32 = 13;

pub fn sequence() -> u32 {
    unsafe { GetClipboardSequenceNumber() }
}

pub fn read_code(game_pid: u32) -> Option<String> {
    if game_pid == 0 || unsafe { OpenClipboard(ptr::null_mut()) } == 0 {
        return None;
    }
    let code = read_open_clipboard(game_pid);
    unsafe { CloseClipboard() };
    code
}

fn read_open_clipboard(game_pid: u32) -> Option<String> {
    let owner = unsafe { GetClipboardOwner() };
    let mut owner_pid = 0;
    if owner.is_null()
        || unsafe { GetWindowThreadProcessId(owner, &mut owner_pid) } == 0
        || owner_pid != game_pid
    {
        return None;
    }
    let handle = unsafe { GetClipboardData(CF_UNICODETEXT) };
    if handle.is_null() {
        return None;
    }
    let bytes = unsafe { GlobalSize(handle) };
    if !(2..=256).contains(&bytes) {
        return None;
    }
    let data = unsafe { GlobalLock(handle) }.cast::<u16>();
    if data.is_null() {
        return None;
    }
    // Windows can round up the allocation. Only the text through its terminator is meaningful.
    let code = decode_code(unsafe { slice::from_raw_parts(data, bytes / 2) });
    unsafe { GlobalUnlock(handle) };
    code
}

fn decode_code(text: &[u16]) -> Option<String> {
    let end = text.iter().position(|&unit| unit == 0)?;
    let code = String::from_utf16(&text[..end]).ok()?;
    crate::presence::valid_party_code(&code).then_some(code)
}
