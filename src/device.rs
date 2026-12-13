use crate::protocol::*;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;
use std::time::{Duration, Instant};

const SETTINGS_START: u16 = 0x2022;
const SETTINGS_COUNT: u16 = 0x208A - SETTINGS_START;

#[derive(Debug, Clone)]
pub enum DeviceCommand { Reconnect, RefreshAll, WriteReg(u16, u16), WriteBand(EqBand), EnableCustomEq, RestoreBackup }

#[derive(Debug, Clone)]
pub enum DeviceEvent {
    Connected { info: DeviceInfo, state: MicState, has_backup: bool },
    Disconnected(String), RegisterChanged(u16, u16), LevelMeter(f32), Status(String), Error(String),
}

#[derive(Serialize, Deserialize)]
struct BackupSnapshot { model: String, firmware: String, regs: BTreeMap<String, u16> }

enum HidErr { Disconnected(String), Protocol(String) }

#[cfg(target_os = "linux")]
mod platform {
    use super::*;
    use std::ffi::CString;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
    use std::sync::Arc;

    pub struct Wake(Option<Arc<OwnedFd>>);
    impl Clone for Wake { fn clone(&self) -> Self { Self(self.0.clone()) } }
    impl Wake {
        pub fn new() -> Self {
            let raw = unsafe { libc::eventfd(0, libc::EFD_NONBLOCK | libc::EFD_CLOEXEC) };
            Self((raw >= 0).then(|| Arc::new(unsafe { OwnedFd::from_raw_fd(raw) })))
        }
        pub fn pulse(&self) {
            if let Some(ref f) = self.0 { let one = 1u64; unsafe { libc::write(f.as_raw_fd(), &one as *const u64 as *const _, 8); } }
        }
        pub fn drain(&self) {
            if let Some(ref f) = self.0 { let mut b = 0u64; unsafe { libc::read(f.as_raw_fd(), &mut b as *mut u64 as *mut _, 8); } }
        }
    }

    pub struct Transport { fd: OwnedFd, pub path: String }
    impl Transport {
        pub fn open() -> Result<Self, String> {
            let mut names: Vec<_> = fs::read_dir("/sys/class/hidraw").map_err(|e| e.to_string())?
                .filter_map(|e| e.ok()?.file_name().into_string().ok()).collect();
            names.sort();
            let path = names.into_iter().find_map(|name| {
                let txt = fs::read_to_string(format!("/sys/class/hidraw/{name}/device/uevent")).ok()?;
                txt.lines().find_map(|l| l.strip_prefix("HID_ID="))
                    .and_then(|id| u16::from_str_radix(id.split(':').nth(1)?, 16).ok())
                    .filter(|&vid| vid == MAONO_VID).map(|_| format!("/dev/{name}"))
            }).ok_or("No Maono USB microphone found (VID 0x352F). Plug in your PD100X over USB.")?;

            let c = CString::new(path.as_str()).map_err(|e| e.to_string())?;
            let raw = unsafe { libc::open(c.as_ptr(), libc::O_RDWR | libc::O_NONBLOCK | libc::O_CLOEXEC) };
            if raw < 0 { return Err(format!("Cannot open {path}: {}", std::io::Error::last_os_error())); }
            let fd = unsafe { OwnedFd::from_raw_fd(raw) };
            let mut buf = [0u8; PACKET_SIZE];
            while unsafe { libc::read(fd.as_raw_fd(), buf.as_mut_ptr() as *mut _, buf.len()) } > 0 {}
            Ok(Self { fd, path })
        }

        pub fn read_pkt(&self, timeout_ms: i32) -> Result<Option<ParsedPacket>, HidErr> {
            let mut pfd = libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
            if unsafe { libc::poll(&mut pfd, 1, timeout_ms) } <= 0 { return Ok(None); }
            if (pfd.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                return Err(HidErr::Disconnected("PD100X unplugged".into()));
            }
            if (pfd.revents & libc::POLLIN) == 0 { return Ok(None); }
            let mut buf = [0u8; PACKET_SIZE];
            let n = unsafe { libc::read(self.fd.as_raw_fd(), buf.as_mut_ptr() as *mut _, buf.len()) };
            if n < 0 {
                let e = std::io::Error::last_os_error();
                return if e.kind() == std::io::ErrorKind::WouldBlock { Ok(None) } else { Err(HidErr::Disconnected(format!("HID read: {e}"))) };
            }
            if n == 0 { return Err(HidErr::Disconnected("HID device disconnected".into())); }
            Ok(parse_packet(&buf[..n as usize]))
        }

        pub fn write_raw(&self, pkt: &[u8; PACKET_SIZE]) -> Result<(), HidErr> {
            if unsafe { libc::write(self.fd.as_raw_fd(), pkt.as_ptr() as *const _, pkt.len()) } < 0 {
                let e = std::io::Error::last_os_error();
                return match e.raw_os_error() {
                    Some(libc::ENODEV | libc::EIO) => Err(HidErr::Disconnected(format!("PD100X disconnected: {e}"))),
                    _ => Err(HidErr::Protocol(format!("HID write: {e}"))),
                };
            }
            Ok(())
        }

        pub fn wait_idle(&self, wake: &Wake) -> Result<Option<ParsedPacket>, HidErr> {
            let mut pfds = [
                libc::pollfd { fd: self.fd.as_raw_fd(), events: libc::POLLIN, revents: 0 },
                libc::pollfd { fd: wake.0.as_ref().map_or(-1, |f| f.as_raw_fd()), events: libc::POLLIN, revents: 0 },
            ];
            let nfds = if pfds[1].fd >= 0 { 2 } else { 1 };
            if unsafe { libc::poll(pfds.as_mut_ptr(), nfds, if nfds == 2 { -1 } else { 50 }) } > 0 {
                if nfds == 2 && (pfds[1].revents & libc::POLLIN) != 0 { wake.drain(); }
                if (pfds[0].revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL)) != 0 {
                    return Err(HidErr::Disconnected("PD100X unplugged".into()));
                }
                if (pfds[0].revents & libc::POLLIN) != 0 { return self.read_pkt(0); }
            }
            Ok(None)
        }
    }
}

#[cfg(not(target_os = "linux"))]
mod platform {
    use super::*;
    use hidapi::{HidApi, HidDevice};

    #[derive(Clone)]
    pub struct Wake;
    impl Wake {
        pub fn new() -> Self { Self }
        pub fn pulse(&self) {}
        pub fn drain(&self) {}
    }

    pub struct Transport { dev: HidDevice, pub path: String }
    impl Transport {
        pub fn open() -> Result<Self, String> {
            let api = HidApi::new().map_err(|e| format!("HID init: {e}"))?;
            let list: Vec<_> = api.device_list().filter(|d| d.vendor_id() == MAONO_VID).collect();
            let chosen = list.iter().find(|d| d.usage_page() == VENDOR_USAGE_PAGE)
                .or_else(|| list.first())
                .ok_or("No Maono USB microphone found (VID 0x352F). Plug in your PD100X over USB.")?;
            let path = chosen.path().to_string_lossy().into_owned();
            let dev = chosen.open_device(&api).map_err(|e| format!("Cannot open PD100X HID: {e}"))?;
            let mut buf = [0u8; PACKET_SIZE];
            while dev.read_timeout(&mut buf, 0).unwrap_or(0) > 0 {}
            Ok(Self { dev, path })
        }

        pub fn read_pkt(&self, timeout_ms: i32) -> Result<Option<ParsedPacket>, HidErr> {
            let mut buf = [0u8; PACKET_SIZE];
            match self.dev.read_timeout(&mut buf, timeout_ms) {
                Ok(0) => Ok(None),
                Ok(n) => Ok(parse_packet(&buf[..n])),
                Err(e) => Err(HidErr::Disconnected(format!("HID read: {e}"))),
            }
        }

        pub fn write_raw(&self, pkt: &[u8; PACKET_SIZE]) -> Result<(), HidErr> {
            self.dev.write(pkt).map(|_| ()).map_err(|e| HidErr::Disconnected(format!("HID write: {e}")))
        }

        pub fn wait_idle(&self, _wake: &Wake) -> Result<Option<ParsedPacket>, HidErr> {
            self.read_pkt(15)
        }
    }
}

pub struct DeviceHandle { tx: Option<Sender<DeviceCommand>>, wake: platform::Wake }

impl DeviceHandle {
    pub fn spawn() -> (Self, Receiver<DeviceEvent>) {
        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (ev_tx, ev_rx) = mpsc::channel();
        let wake = platform::Wake::new();
        let wake_w = wake.clone();
        thread::Builder::new().name("pd100x-hid".into()).spawn(move || worker_loop(cmd_rx, ev_tx, wake_w)).expect("spawn HID thread");
        (Self { tx: Some(cmd_tx), wake }, ev_rx)
    }

    pub fn send(&self, cmd: DeviceCommand) {
        if let Some(ref tx) = self.tx { if tx.send(cmd).is_ok() { self.wake.pulse(); } }
    }
}

impl Drop for DeviceHandle {
    fn drop(&mut self) { self.tx.take(); self.wake.pulse(); }
}

pub fn backup_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from("."));
    #[cfg(target_os = "macos")]
    let base = std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support")).unwrap_or_else(|| PathBuf::from("."));
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let base = std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("pd100x").join("backup_initial.json")
}

fn save_backup(info: &DeviceInfo, regs: &BTreeMap<u16, u16>) -> bool {
    let path = backup_path();
    if path.exists() { return true; }
    if regs.len() < SETTINGS_COUNT as usize { return false; }
    let _ = path.parent().map(fs::create_dir_all);
    let snap = BackupSnapshot {
        model: info.model.clone(), firmware: info.firmware.clone(),
        regs: regs.iter().filter(|(k, _)| (0x2022..=0x2089).contains(*k)).map(|(k, v)| (format!("0x{k:04x}"), *v)).collect(),
    };
    serde_json::to_string_pretty(&snap).ok().and_then(|j| fs::write(path, j).ok()).is_some()
}

fn load_backup() -> Result<BTreeMap<u16, u16>, String> {
    let snap: BackupSnapshot = serde_json::from_str(&fs::read_to_string(backup_path()).map_err(|e| format!("Backup missing: {e}"))?)
        .map_err(|e| format!("Invalid backup: {e}"))?;
    Ok(snap.regs.into_iter().filter_map(|(k, v)| u16::from_str_radix(k.trim_start_matches("0x"), 16).ok().map(|a| (a, v))).collect())
}

struct HidConn { io: platform::Transport, info: DeviceInfo, last_write: Instant }

impl HidConn {
    fn open() -> Result<Self, String> {
        let io = platform::Transport::open()?;
        let info = DeviceInfo { path: io.path.clone(), model: "PD100X".into(), firmware: "?.?.?".into() };
        let mut conn = Self { io, info, last_write: Instant::now() - Duration::from_secs(1) };
        let id = conn.read_range(0x0003, 11, None);
        if id.len() >= 8 { let m = decode_string_words(&id[..8]); if !m.is_empty() { conn.info.model = m; } }
        if id.len() >= 11 { conn.info.firmware = format!("{}.{}.{}", id[8], id[9], id[10]); }
        Ok(conn)
    }

    fn forward(words: &[u16], ev: Option<&Sender<DeviceEvent>>) {
        let Some(tx) = ev else { return };
        for p in words.chunks_exact(2) {
            let _ = tx.send(if p[0] == REG_LEVEL_METER { DeviceEvent::LevelMeter(raw_to_db(p[1])) } else { DeviceEvent::RegisterChanged(p[0], p[1]) });
        }
    }

    fn read_one(&self, addr: u16, ev: Option<&Sender<DeviceEvent>>) -> Option<u16> {
        self.io.write_raw(&make_packet(TYPE_READ_ONE, &[addr]).ok()?).ok()?;
        let dl = Instant::now() + Duration::from_millis(200);
        while Instant::now() < dl {
            match self.io.read_pkt(25) {
                Ok(Some(p)) if p.ptype == TYPE_READ_ONE && p.len >= 2 && p.words[0] == addr => return Some(p.words[1]),
                Ok(Some(p)) if p.ptype == TYPE_WRITE => Self::forward(p.slice(), ev),
                Err(_) => return None, _ => {}
            }
        }
        None
    }

    fn read_range(&self, start: u16, count: u16, ev: Option<&Sender<DeviceEvent>>) -> Vec<u16> {
        let (mut out, mut off) = (Vec::with_capacity(count as usize), 0u16);
        while off < count {
            let (chunk, addr) = ((count - off).min(26), start + off);
            let mut got = None;
            if let Ok(pkt) = make_packet(TYPE_READ_RANGE, &[addr, chunk]) {
                if self.io.write_raw(&pkt).is_ok() {
                    let dl = Instant::now() + Duration::from_millis(200);
                    while Instant::now() < dl {
                        match self.io.read_pkt(25) {
                            Ok(Some(p)) if p.ptype == TYPE_READ_RANGE && p.len >= 2 + chunk as usize && p.words[0] == addr && p.words[1] == chunk => {
                                got = Some(p.words[2..2 + chunk as usize].to_vec()); break;
                            }
                            Ok(Some(p)) if p.ptype == TYPE_WRITE => Self::forward(p.slice(), ev),
                            Err(_) => break, _ => {}
                        }
                    }
                }
            }
            if let Some(v) = got { out.extend(v); } else {
                for i in 0..chunk { match self.read_one(addr + i, ev) { Some(v) => out.push(v), None => return out } }
            }
            off += chunk;
        }
        out
    }

    fn read_all(&self, ev: Option<&Sender<DeviceEvent>>) -> BTreeMap<u16, u16> {
        self.read_range(SETTINGS_START, SETTINGS_COUNT, ev).into_iter().enumerate().map(|(i, v)| (SETTINGS_START + i as u16, v)).collect()
    }

    fn write_pairs(&mut self, pairs: &[(u16, u16)], ev: Option<&Sender<DeviceEvent>>) -> Result<(), HidErr> {
        if pairs.is_empty() { return Ok(()); }
        let mut words = [0u16; MAX_WORDS];
        let mut n = 0;
        for &(a, v) in pairs { validate_write_addr(a).map_err(HidErr::Protocol)?; words[n] = a; words[n + 1] = v; n += 2; }
        if let Some(rem) = Duration::from_millis(48).checked_sub(self.last_write.elapsed()) { thread::sleep(rem); }
        self.io.write_raw(&make_packet(TYPE_WRITE, &words[..n]).map_err(HidErr::Protocol)?)?;
        self.last_write = Instant::now();
        let dl = Instant::now() + Duration::from_millis(350);
        while Instant::now() < dl {
            match self.io.read_pkt(25)? {
                Some(p) if p.ptype == TYPE_ACK => return match p.words[0] { 0 => Ok(()), s => Err(HidErr::Protocol(format!("Write rejected ({s})"))) },
                Some(p) if p.ptype == TYPE_WRITE => Self::forward(p.slice(), ev),
                _ => {}
            }
        }
        Err(HidErr::Protocol("Timed out waiting for PD100X write ACK".into()))
    }
}

fn connect_sync(ev: &Sender<DeviceEvent>) -> Option<HidConn> {
    match HidConn::open() {
        Ok(c) => {
            let regs = c.read_all(Some(ev));
            let has_backup = save_backup(&c.info, &regs);
            let _ = ev.send(DeviceEvent::Connected { info: c.info.clone(), state: MicState::from_regs(&regs), has_backup });
            Some(c)
        }
        Err(e) => { let _ = ev.send(DeviceEvent::Disconnected(e)); None }
    }
}

fn drain_cmds(rx: &Receiver<DeviceCommand>, out: &mut Vec<DeviceCommand>) -> bool {
    loop {
        match rx.try_recv() {
            Ok(c) => out.push(c), Err(TryRecvError::Empty) => return false, Err(TryRecvError::Disconnected) => return true,
        }
    }
}

fn worker_loop(cmd_rx: Receiver<DeviceCommand>, ev_tx: Sender<DeviceEvent>, wake: platform::Wake) {
    let (mut conn, mut cmds) = (connect_sync(&ev_tx), Vec::new());
    loop {
        cmds.clear();
        let mut closed = drain_cmds(&cmd_rx, &mut cmds);
        if cmds.is_empty() && closed { break; }
        if cmds.is_empty() {
            if let Some(ref c) = conn {
                match c.io.wait_idle(&wake) {
                    Ok(Some(p)) if p.ptype == TYPE_WRITE => HidConn::forward(p.slice(), Some(&ev_tx)),
                    Err(HidErr::Disconnected(e)) => { let _ = ev_tx.send(DeviceEvent::Disconnected(e)); conn = None; }
                    _ => {}
                }
                closed = drain_cmds(&cmd_rx, &mut cmds);
                if cmds.is_empty() && closed { break; }
            } else {
                match cmd_rx.recv() {
                    Ok(c) => { wake.drain(); cmds.push(c); closed = drain_cmds(&cmd_rx, &mut cmds); }
                    Err(_) => break,
                }
            }
        }
        if cmds.is_empty() { continue; }

        let (mut regs_w, mut bands_w, mut actions) = (BTreeMap::new(), BTreeMap::new(), Vec::new());
        for cmd in cmds.drain(..) {
            match cmd {
                DeviceCommand::WriteReg(a, v) => { regs_w.insert(a, v); }
                DeviceCommand::WriteBand(b) => { bands_w.insert(b.base, b); }
                a @ (DeviceCommand::RestoreBackup | DeviceCommand::Reconnect) => { regs_w.clear(); bands_w.clear(); actions.push(a); }
                a => actions.push(a),
            }
        }
        let on_err = |err: HidErr, conn: &mut Option<HidConn>| match err {
            HidErr::Disconnected(e) => { let _ = ev_tx.send(DeviceEvent::Disconnected(e)); *conn = None; }
            HidErr::Protocol(e) => { let _ = ev_tx.send(DeviceEvent::Error(e)); }
        };
        if let Some(ref mut c) = conn {
            let mut failed = None;
            for (a, v) in regs_w { if let Err(e) = c.write_pairs(&[(a, v)], Some(&ev_tx)) { failed = Some(e); break; } }
            if failed.is_none() { for (_, b) in bands_w { if let Err(e) = c.write_pairs(&b.to_pairs(), Some(&ev_tx)) { failed = Some(e); break; } } }
            if let Some(e) = failed { on_err(e, &mut conn); }
        }
        for act in actions {
            match act {
                DeviceCommand::Reconnect => conn = connect_sync(&ev_tx),
                DeviceCommand::RefreshAll => if let Some(ref c) = conn {
                    let state = MicState::from_regs(&c.read_all(Some(&ev_tx)));
                    let _ = ev_tx.send(DeviceEvent::Connected { info: c.info.clone(), state, has_backup: backup_path().exists() });
                    let _ = ev_tx.send(DeviceEvent::Status("Refreshed from microphone".into()));
                } else { conn = connect_sync(&ev_tx); },
                DeviceCommand::EnableCustomEq => if let Some(ref mut c) = conn {
                    match c.write_pairs(&[(REG_HOST_FLAG, 1)], Some(&ev_tx)).and_then(|_| c.write_pairs(&[(REG_EQ_MODE, 20)], Some(&ev_tx))) {
                        Ok(()) => { let _ = ev_tx.send(DeviceEvent::RegisterChanged(REG_EQ_MODE, 20)); let _ = ev_tx.send(DeviceEvent::Status("Custom EQ mode enabled (0x2025 = 20)".into())); }
                        Err(e) => on_err(e, &mut conn),
                    }
                },
                DeviceCommand::RestoreBackup => if let Some(ref mut c) = conn {
                    match load_backup() {
                        Ok(saved) => {
                            let mut err = None;
                            for &b in TONE_BASES.iter().chain(EQ_BASES.iter()) {
                                if (0..5).all(|i| saved.contains_key(&(b + i))) {
                                    let p: [(u16, u16); 5] = std::array::from_fn(|i| (b + i as u16, saved[&(b + i as u16)]));
                                    if let Err(e) = c.write_pairs(&p, Some(&ev_tx)) { err = Some(e); break; }
                                }
                            }
                            if err.is_none() {
                                for r in RESTORE_SCALARS { if let Some(&v) = saved.get(&r) { if let Err(e) = c.write_pairs(&[(r, v)], Some(&ev_tx)) { err = Some(e); break; } } }
                            }
                            if let Some(e) = err { on_err(e, &mut conn); } else {
                                let state = MicState::from_regs(&c.read_all(Some(&ev_tx)));
                                let _ = ev_tx.send(DeviceEvent::Connected { info: c.info.clone(), state, has_backup: true });
                                let _ = ev_tx.send(DeviceEvent::Status("Restored original hardware backup".into()));
                            }
                        }
                        Err(e) => { let _ = ev_tx.send(DeviceEvent::Error(e)); }
                    }
                },
                _ => {}
            }
        }
        if closed { break; }
    }
}
