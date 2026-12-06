use serde_json::{Value, json};
use std::{
    fs::{File, OpenOptions},
    io::{self, Read, Write},
    os::windows::{fs::OpenOptionsExt, io::AsRawHandle},
};
use windows_sys::Win32::System::Pipes::PeekNamedPipe;

const MAX_FRAME: usize = 1024 * 1024;

pub enum Event {
    Join(String),
    ActivityReply(Value),
}

pub struct Connection {
    pipe: File,
    buffer: Vec<u8>,
    ready: bool,
    pending: Option<(u32, Value)>,
    nonce: u64,
}

impl Connection {
    pub fn connect(app: &str) -> io::Result<Self> {
        let pipe = (0..10)
            .find_map(|n| {
                OpenOptions::new()
                    // Discord only needs a byte stream. Give the pipe server anonymous impersonation level.
                    .security_qos_flags(0)
                    .access_mode(3)
                    .open(format!(r"\\.\pipe\discord-ipc-{n}"))
                    .ok()
            })
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "Discord is unavailable"))?;
        let mut client = Self {
            pipe,
            buffer: Vec::new(),
            ready: false,
            pending: None,
            nonce: 0,
        };
        client.send(0, &json!({"v":1,"client_id":app}))?;
        Ok(client)
    }

    pub fn set_activity(&mut self, pid: u32, activity: &Value) -> io::Result<()> {
        if !self.ready {
            self.pending = Some((pid, activity.clone()));
            return Ok(());
        }
        self.nonce += 1;
        self.send(1, &json!({"cmd":"SET_ACTIVITY","args":{"pid":pid,"activity":activity},"nonce":self.nonce.to_string()}))
    }

    fn send(&mut self, opcode: u32, value: &Value) -> io::Result<()> {
        let json = serde_json::to_vec(value)?;
        let mut frame = Vec::with_capacity(8 + json.len());
        frame.extend_from_slice(&opcode.to_le_bytes());
        frame.extend_from_slice(&(json.len() as u32).to_le_bytes());
        frame.extend_from_slice(&json);
        self.pipe.write_all(&frame)
    }

    pub fn poll(&mut self) -> io::Result<Vec<Event>> {
        let mut available = 0;
        // The Discord pipe uses byte mode. Read only bytes already in the pipe.
        if unsafe {
            PeekNamedPipe(
                self.pipe.as_raw_handle(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut available,
                std::ptr::null_mut(),
            )
        } == 0
        {
            return Err(io::Error::last_os_error());
        }
        if available > 0 {
            let mut bytes = vec![0; available.min(64 * 1024) as usize];
            self.pipe.read_exact(&mut bytes)?;
            self.buffer.extend_from_slice(&bytes);
        }

        let mut events = Vec::new();
        while let Some((opcode, value)) = next_frame(&mut self.buffer)? {
            match opcode {
                1 if value["cmd"] == "DISPATCH" && value["evt"] == "READY" => {
                    self.ready = true;
                    self.send(1, &json!({"cmd":"SUBSCRIBE","evt":"ACTIVITY_JOIN","args":{},"nonce":"subscribe"}))?;
                    if let Some((pid, activity)) = self.pending.take() {
                        self.set_activity(pid, &activity)?;
                    }
                }
                1 if value["cmd"] == "DISPATCH" && value["evt"] == "ACTIVITY_JOIN" => {
                    if let Some(secret) = value["data"]["secret"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 128)
                    {
                        events.push(Event::Join(secret.to_owned()));
                    }
                }
                1 if value["cmd"] == "SET_ACTIVITY" => events.push(Event::ActivityReply(value)),
                2 => {
                    return Err(io::Error::new(
                        io::ErrorKind::ConnectionAborted,
                        "Discord closed the connection",
                    ));
                }
                3 => self.send(4, &value)?,
                _ => {}
            }
        }
        Ok(events)
    }
}

fn next_frame(bytes: &mut Vec<u8>) -> io::Result<Option<(u32, Value)>> {
    if bytes.len() < 8 {
        return Ok(None);
    }
    let opcode = u32::from_le_bytes(bytes[..4].try_into().unwrap());
    let size = u32::from_le_bytes(bytes[4..8].try_into().unwrap()) as usize;
    if size > MAX_FRAME {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "Discord frame exceeds the size limit",
        ));
    }
    if bytes.len() < size + 8 {
        return Ok(None);
    }
    let value = serde_json::from_slice(&bytes[8..size + 8])?;
    bytes.drain(..size + 8);
    Ok(Some((opcode, value)))
}
