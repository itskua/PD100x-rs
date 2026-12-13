use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const REPORT_ID: u8 = 0x4B;
pub const MAGIC: u8 = 0xC4;
pub const PACKET_SIZE: usize = 64;
pub const MAX_WORDS: usize = 28;

pub const TYPE_ACK: u8 = 2;
pub const TYPE_WRITE: u8 = 3;
pub const TYPE_READ_ONE: u8 = 4;
pub const TYPE_BULK_WRITE_FORBIDDEN: u8 = 5;
pub const TYPE_READ_RANGE: u8 = 6;

pub const MAONO_VID: u16 = 0x352F;
#[cfg(not(target_os = "linux"))]
pub const VENDOR_USAGE_PAGE: u16 = 0xFF01;
pub const REG_DFU_FORBIDDEN: u16 = 0x1008;
pub const REG_FACTORY_RESET_FORBIDDEN: u16 = 0x100A;

pub const REG_MUTE: u16 = 0x2022;
pub const REG_MIC_VOL: u16 = 0x2023;
pub const REG_EQ_MODE: u16 = 0x2025;
pub const REG_COMP_EN: u16 = 0x2026;
pub const REG_COMP_THRESH: u16 = 0x2027;
pub const REG_LIM_EN: u16 = 0x202C;
pub const REG_LIM_THRESH: u16 = 0x202D;
pub const REG_HP_VOL: u16 = 0x2030;
pub const REG_MONITOR: u16 = 0x2031;
pub const REG_LEVEL_METER: u16 = 0x2034;
pub const REG_HOST_FLAG: u16 = 0x2035;
pub const REG_LIGHT_EN: u16 = 0x2036;
pub const REG_LIGHT_BRIGHT: u16 = 0x2037;
pub const REG_LIGHT_COLOR: u16 = 0x2038;
pub const REG_LIGHT_LINK: u16 = 0x2039;
pub const REG_NC_EN: u16 = 0x203A;
pub const REG_NC_LEVEL: u16 = 0x203B;

pub const TONE_BASES: [u16; 3] = [0x203E, 0x2043, 0x2048];
pub const TONE_LABELS: [&str; 3] = ["Bass", "Mid", "Treble"];
pub const EQ_BASES: [u16; 7] = [0x204D, 0x2052, 0x2057, 0x205C, 0x2061, 0x2066, 0x206B];
pub const EQ_LABELS: [&str; 7] = ["Band 1", "Band 2", "Band 3", "Band 4", "Band 5", "High-Pass", "Low-Pass"];

pub const RESTORE_SCALARS: [u16; 14] = [
    REG_EQ_MODE, REG_MIC_VOL, REG_COMP_EN, REG_COMP_THRESH, REG_LIM_EN, REG_LIM_THRESH,
    REG_HP_VOL, REG_MONITOR, REG_LIGHT_EN, REG_LIGHT_BRIGHT, REG_LIGHT_COLOR, REG_LIGHT_LINK,
    REG_NC_EN, REG_NC_LEVEL,
];

pub const RGB_COLORS: [(u16, &str, u32); 10] = [
    (0, "White", 0xF4F4F5), (1, "Red", 0xEF4444), (2, "Orange", 0xF97316),
    (3, "Yellow", 0xEAB308), (4, "Green", 0x22C55E), (5, "Cyan", 0x06B6D4),
    (6, "Blue", 0x3B82F6), (7, "Pink", 0xEC4899), (8, "RGB Wave", 0xA855F7),
    (9, "Static RGB", 0x6366F1),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FilterType { Peak = 0, LowPass = 1, HighPass = 2, LowShelf = 3, HighShelf = 4 }

impl FilterType {
    pub fn from_raw(v: u16) -> Self {
        match v { 1 => Self::LowPass, 2 => Self::HighPass, 3 => Self::LowShelf, 4 => Self::HighShelf, _ => Self::Peak }
    }
    pub fn label(self) -> &'static str {
        match self { Self::Peak => "Peak", Self::LowPass => "Low-Pass", Self::HighPass => "High-Pass", Self::LowShelf => "Low-Shelf", Self::HighShelf => "High-Shelf" }
    }
    pub fn next(self) -> Self {
        match self { Self::Peak => Self::LowShelf, Self::LowShelf => Self::HighShelf, Self::HighShelf => Self::HighPass, Self::HighPass => Self::LowPass, Self::LowPass => Self::Peak }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EqBand {
    pub base: u16, pub enabled: bool, pub filter_type: FilterType, pub freq_hz: u16, pub gain_db: f32, pub q: f32,
}

impl EqBand {
    pub const fn new(base: u16, filter_type: FilterType, freq_hz: u16, q: f32) -> Self {
        Self { base, enabled: true, filter_type, freq_hz, gain_db: 0.0, q }
    }
    pub fn from_regs(base: u16, regs: &BTreeMap<u16, u16>) -> Self {
        let g = |o| regs.get(&(base + o)).copied();
        Self {
            base, enabled: g(0).unwrap_or(0) != 0, filter_type: FilterType::from_raw(g(1).unwrap_or(0)),
            freq_hz: g(2).unwrap_or(1000).clamp(20, 20000), gain_db: raw_to_db(g(3).unwrap_or(2000)), q: raw_to_q(g(4).unwrap_or(100)),
        }
    }
    pub fn to_pairs(self) -> [(u16, u16); 5] {
        [(self.base, u16::from(self.enabled)), (self.base + 1, self.filter_type as u16),
         (self.base + 2, self.freq_hz.clamp(20, 20000)), (self.base + 3, db_to_raw(self.gain_db)), (self.base + 4, q_to_raw(self.q))]
    }
}

#[derive(Debug, Clone, Default)]
pub struct DeviceInfo { pub path: String, pub model: String, pub firmware: String }

#[derive(Debug, Clone)]
pub struct MicState {
    pub muted: bool, pub mic_vol: u16, pub eq_mode: u16,
    pub comp_enabled: bool, pub comp_thresh_db: f32, pub lim_enabled: bool, pub lim_thresh_db: f32,
    pub hp_vol: u16, pub direct_monitor: bool,
    pub light_enabled: bool, pub light_brightness: u16, pub light_color: u16, pub light_linkage: bool,
    pub nc_enabled: bool, pub nc_level: u16,
    pub tone_bands: [EqBand; 3], pub eq_bands: [EqBand; 7],
}

impl Default for MicState {
    fn default() -> Self {
        use FilterType::*;
        Self {
            muted: false, mic_vol: 72, eq_mode: 20, comp_enabled: false, comp_thresh_db: 0.0,
            lim_enabled: false, lim_thresh_db: 0.0, hp_vol: 80, direct_monitor: false,
            light_enabled: false, light_brightness: 100, light_color: 0, light_linkage: false,
            nc_enabled: false, nc_level: 20,
            tone_bands: [EqBand::new(TONE_BASES[0], Peak, 100, 1.0), EqBand::new(TONE_BASES[1], Peak, 1000, 1.0), EqBand::new(TONE_BASES[2], Peak, 10000, 1.0)],
            eq_bands: [
                EqBand::new(EQ_BASES[0], LowShelf, 80, 0.8), EqBand::new(EQ_BASES[1], Peak, 250, 1.2),
                EqBand::new(EQ_BASES[2], Peak, 1250, 1.0), EqBand::new(EQ_BASES[3], Peak, 3200, 1.1),
                EqBand::new(EQ_BASES[4], HighShelf, 8500, 0.7), EqBand::new(EQ_BASES[5], HighPass, 75, 0.7),
                EqBand::new(EQ_BASES[6], LowPass, 12500, 0.7),
            ],
        }
    }
}

impl MicState {
    pub fn from_regs(regs: &BTreeMap<u16, u16>) -> Self {
        let g = |r, d| regs.get(&r).copied().unwrap_or(d);
        Self {
            muted: g(REG_MUTE, 0) != 0, mic_vol: g(REG_MIC_VOL, 0).min(100), eq_mode: g(REG_EQ_MODE, 0),
            comp_enabled: g(REG_COMP_EN, 0) != 0, comp_thresh_db: raw_to_db(g(REG_COMP_THRESH, 2000)),
            lim_enabled: g(REG_LIM_EN, 0) != 0, lim_thresh_db: raw_to_db(g(REG_LIM_THRESH, 2000)),
            hp_vol: g(REG_HP_VOL, 0).min(100), direct_monitor: g(REG_MONITOR, 3000) == 2000,
            light_enabled: g(REG_LIGHT_EN, 0) != 0, light_brightness: g(REG_LIGHT_BRIGHT, 100).min(100),
            light_color: g(REG_LIGHT_COLOR, 0).min(9), light_linkage: g(REG_LIGHT_LINK, 0) != 0,
            nc_enabled: g(REG_NC_EN, 0) != 0, nc_level: raw_to_nc_level(g(REG_NC_LEVEL, 1200)),
            tone_bands: std::array::from_fn(|i| EqBand::from_regs(TONE_BASES[i], regs)),
            eq_bands: std::array::from_fn(|i| EqBand::from_regs(EQ_BASES[i], regs)),
        }
    }

    pub fn apply_reg(&mut self, addr: u16, val: u16) -> bool {
        match addr {
            REG_MUTE => self.muted = val != 0,
            REG_MIC_VOL => self.mic_vol = val.min(100),
            REG_EQ_MODE => self.eq_mode = val,
            REG_COMP_EN => self.comp_enabled = val != 0,
            REG_COMP_THRESH => self.comp_thresh_db = raw_to_db(val),
            REG_LIM_EN => self.lim_enabled = val != 0,
            REG_LIM_THRESH => self.lim_thresh_db = raw_to_db(val),
            REG_HP_VOL => self.hp_vol = val.min(100),
            REG_MONITOR => self.direct_monitor = val == 2000,
            REG_LIGHT_EN => self.light_enabled = val != 0,
            REG_LIGHT_BRIGHT => self.light_brightness = val.min(100),
            REG_LIGHT_COLOR => self.light_color = val.min(9),
            REG_LIGHT_LINK => self.light_linkage = val != 0,
            REG_NC_EN => self.nc_enabled = val != 0,
            REG_NC_LEVEL => self.nc_level = raw_to_nc_level(val),
            _ => {
                for b in self.tone_bands.iter_mut().chain(self.eq_bands.iter_mut()) {
                    if (b.base..b.base + 5).contains(&addr) {
                        match addr - b.base {
                            0 => b.enabled = val != 0,
                            1 => b.filter_type = FilterType::from_raw(val),
                            2 => b.freq_hz = val.clamp(20, 20000),
                            3 => b.gain_db = raw_to_db(val),
                            4 => b.q = raw_to_q(val),
                            _ => {}
                        }
                        return true;
                    }
                }
            }
        }
        false
    }
}

/// Zero-allocation stack-resident decoded HID packet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParsedPacket {
    pub ptype: u8,
    pub words: [u16; MAX_WORDS],
    pub len: usize,
}

impl ParsedPacket {
    pub fn slice(&self) -> &[u16] { &self.words[..self.len] }
}

pub fn db_to_raw(db: f32) -> u16 { (db * 10.0 + 2000.0).round().clamp(0.0, 65535.0) as u16 }
pub fn raw_to_db(raw: u16) -> f32 { (raw as f32 - 2000.0) / 10.0 }
pub fn q_to_raw(q: f32) -> u16 { (q * 100.0).round().clamp(10.0, 2000.0) as u16 }
pub fn raw_to_q(raw: u16) -> f32 { raw as f32 / 100.0 }
pub fn nc_level_to_raw(level: u16) -> u16 { (level.min(40) + 120) * 10 }
pub fn raw_to_nc_level(raw: u16) -> u16 { ((raw as f32 / 10.0) - 120.0).round().clamp(0.0, 40.0) as u16 }

pub fn validate_write_addr(addr: u16) -> Result<(), String> {
    if addr == REG_DFU_FORBIDDEN || addr == REG_FACTORY_RESET_FORBIDDEN {
        return Err(format!("Refusing to write forbidden register 0x{addr:04X}"));
    }
    if !(0x2000..=0x2089).contains(&addr) {
        return Err(format!("Refusing to write out-of-range register 0x{addr:04X}"));
    }
    Ok(())
}

pub fn make_packet(ptype: u8, words: &[u16]) -> Result<[u8; PACKET_SIZE], String> {
    if ptype == TYPE_BULK_WRITE_FORBIDDEN { return Err("Bulk write (type 5) is forbidden".into()); }
    let len = 7 + 2 * words.len();
    if len > 63 { return Err(format!("HID packet too large ({len} bytes)")); }
    let mut pkt = [0u8; PACKET_SIZE];
    pkt[..6].copy_from_slice(&[REPORT_ID, MAGIC, len as u8, 0, 0, ptype]);
    for (i, &w) in words.iter().enumerate() { pkt[6 + i * 2..8 + i * 2].copy_from_slice(&w.to_le_bytes()); }
    let end = 6 + words.len() * 2;
    let sum: u32 = pkt[1..end].iter().map(|&b| b as u32).sum();
    pkt[end..end + 2].copy_from_slice(&((0u32.wrapping_sub(sum) & 0xFFFF) as u16).to_le_bytes());
    Ok(pkt)
}

pub fn parse_packet(data: &[u8]) -> Option<ParsedPacket> {
    if data.len() < 8 || data[0] != REPORT_ID || data[1] != MAGIC { return None; }
    let len = data[2] as usize;
    if len < 7 || 1 + len > data.len() { return None; }
    let body = &data[1..1 + len];
    let pe = body.len() - 2;
    let sum: u32 = body[..pe].iter().map(|&b| b as u32).sum();
    if ((0u32.wrapping_sub(sum) & 0xFFFF) as u16) != u16::from_le_bytes([body[pe], body[pe + 1]]) { return None; }
    let payload = &body[5..pe];
    if payload.len() % 2 != 0 || payload.len() / 2 > MAX_WORDS { return None; }
    let mut words = [0u16; MAX_WORDS];
    for (i, c) in payload.chunks_exact(2).enumerate() { words[i] = u16::from_le_bytes([c[0], c[1]]); }
    Some(ParsedPacket { ptype: body[4], words, len: payload.len() / 2 })
}

pub fn decode_string_words(words: &[u16]) -> String {
    let mut bytes = [0u8; 32];
    let mut n = 0;
    for &w in words {
        for b in w.to_le_bytes() {
            if b == 0 || n == bytes.len() { return String::from_utf8_lossy(&bytes[..n]).trim().into(); }
            bytes[n] = b;
            n += 1;
        }
    }
    String::from_utf8_lossy(&bytes[..n]).trim().into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packet_roundtrip_and_safety() {
        let pkt = make_packet(TYPE_READ_ONE, &[0x2041]).unwrap();
        let parsed = parse_packet(&pkt).unwrap();
        assert_eq!((parsed.ptype, parsed.slice()), (TYPE_READ_ONE, &[0x2041][..]));
        assert!(make_packet(TYPE_BULK_WRITE_FORBIDDEN, &[0x2000]).is_err());
        assert!(validate_write_addr(REG_DFU_FORBIDDEN).is_err());
        assert!(validate_write_addr(REG_FACTORY_RESET_FORBIDDEN).is_err());
        assert!(validate_write_addr(0x2041).is_ok());
    }

    #[test]
    fn encodings_roundtrip() {
        assert_eq!((db_to_raw(12.0), raw_to_db(2120), raw_to_db(1881)), (2120, 12.0, -11.9));
        assert_eq!((q_to_raw(1.0), raw_to_q(70)), (100, 0.7));
        assert_eq!((nc_level_to_raw(20), raw_to_nc_level(1400)), (1400, 20));
    }
}
