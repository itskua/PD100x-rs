use crate::device::{DeviceCommand, DeviceEvent, DeviceHandle, backup_path};
use crate::dsp::{CURVE_POINTS, compute_response_curve, freq_to_log_t, log_t_to_freq};
use crate::protocol::*;
use gpui::{
    AnyElement, Bounds, BoxShadow, Context, FontWeight, Image, ImageFormat, MouseButton,
    MouseDownEvent, MouseMoveEvent, ObjectFit, PathBuilder, Pixels, RenderImage, SharedString,
    Window, canvas, div, img, linear_color_stop, linear_gradient, point, prelude::*, px, quad,
    relative, rgb, rgba, size,
};
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;

const LOGO_PNG: &[u8] = include_bytes!("../assets/pd100x_rs_logo.png");
const BG_ROOT: u32 = 0x0C0D10;
const BG_HEADER: u32 = 0x111318;
const BG_CARD: u32 = 0x15171D;
const BG_ROW: u32 = 0x1C1F27;
const BG_WELL: u32 = 0x090A0D;
const BG_CONTROL: u32 = 0x262A34;
const BG_HOVER: u32 = 0x313643;
const BG_BASS_ROW: u32 = 0x211B15;
const HAIRLINE: u32 = 0xFFFFFF14;
const HAIRLINE_ROW: u32 = 0xFFFFFF0D;
const BORDER_BASS: u32 = 0xFF9F0A42;
const TEXT_PRI: u32 = 0xF5F5F7;
const TEXT_SEC: u32 = 0xEBEBF599;
const TEXT_MUT: u32 = 0xEBEBF573;
const SYS_BLUE: u32 = 0x0A84FF;
const SYS_CYAN: u32 = 0x32D2FF;
const SYS_GREEN: u32 = 0x30D158;
const SYS_AMBER: u32 = 0xFF9F0A;
const SYS_RED: u32 = 0xFF453A;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab { General, Equalizer }

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Slider {
    ToneGain(usize), MicVol, HpVol, NcLevel,
    EqFreq(usize), EqGain(usize), EqQ(usize),
    CompThresh, LimThresh, LightBright,
}

impl Slider {
    fn key(self) -> usize {
        match self {
            Self::ToneGain(i) => i, Self::MicVol => 10, Self::HpVol => 11, Self::NcLevel => 12,
            Self::EqFreq(i) => 20 + i, Self::EqGain(i) => 30 + i, Self::EqQ(i) => 40 + i,
            Self::CompThresh => 50, Self::LimThresh => 51, Self::LightBright => 52,
        }
    }
}

fn alpha_hex(hex: u32, a: u8) -> u32 { (hex << 8) | a as u32 }
fn thumb_shadows() -> Vec<BoxShadow> {
    vec![
        BoxShadow::new(px(0.0), px(1.5), rgba(0x00000059).into()).blur_radius(px(3.5)),
        BoxShadow::new(px(0.0), px(0.5), rgba(0x0000002E).into()).blur_radius(px(1.0)),
    ]
}
fn card() -> gpui::Div {
    div().flex().flex_col().rounded(px(14.0)).bg(rgb(BG_CARD)).border_1().border_color(rgba(HAIRLINE))
        .shadow(vec![BoxShadow::new(px(0.0), px(4.0), rgba(0x00000028).into()).blur_radius(px(12.0))])
}

pub struct Pd100xApp {
    device: DeviceHandle, logo: Arc<RenderImage>, tab: Tab, connected: bool, info: DeviceInfo,
    state: MicState, has_backup: bool, level_db: f32, peak_db: f32,
    status: SharedString, error: Option<SharedString>, drag: Option<Slider>,
    bounds: Rc<RefCell<HashMap<Slider, Bounds<Pixels>>>>,
    tone_curve: [(f32, f32); CURVE_POINTS], combined_curve: [(f32, f32); CURVE_POINTS],
}

impl Pd100xApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (device, rx) = DeviceHandle::spawn();
        let logo = Image::from_bytes(ImageFormat::Png, LOGO_PNG.to_vec())
            .to_image_data(cx.svg_renderer()).expect("valid embedded logo PNG");

        cx.spawn(async move |this, cx| {
            let rx = Arc::new(std::sync::Mutex::new(rx));
            loop {
                let rx_bg = rx.clone();
                let batch = cx.background_executor().spawn(async move {
                    let g = rx_bg.lock().ok()?;
                    let first = g.recv().ok()?;
                    let mut v = vec![first];
                    v.extend(g.try_iter());
                    Some(v)
                }).await;
                let Some(events) = batch else { break };
                if this.update(cx, |app, cx| {
                    if events.into_iter().fold(false, |acc, ev| app.handle_event(ev) || acc) { cx.notify(); }
                }).is_err() { break; }
            }
        }).detach();

        let state = MicState::default();
        let (tone_curve, combined_curve) = Self::eval_curves(&state);
        Self {
            device, logo, tab: Tab::General, connected: false, info: DeviceInfo::default(), state,
            has_backup: backup_path().exists(), level_db: -60.0, peak_db: -60.0,
            status: "Connecting to PD100X...".into(), error: None, drag: None,
            bounds: Rc::new(RefCell::new(HashMap::new())), tone_curve, combined_curve,
        }
    }

    fn eval_curves(s: &MicState) -> ([(f32, f32); CURVE_POINTS], [(f32, f32); CURVE_POINTS]) {
        let mut all = [s.tone_bands[0]; 10];
        all[..3].copy_from_slice(&s.tone_bands);
        all[3..].copy_from_slice(&s.eq_bands);
        (compute_response_curve(&s.tone_bands), compute_response_curve(&all))
    }

    fn refresh_curves(&mut self) { (self.tone_curve, self.combined_curve) = Self::eval_curves(&self.state); }

    fn handle_event(&mut self, ev: DeviceEvent) -> bool {
        match ev {
            DeviceEvent::Connected { info, state, has_backup } => {
                self.connected = true;
                self.status = format!("Connected • {} FW {} ({})", info.model, info.firmware, info.path).into();
                self.info = info; self.state = state; self.has_backup = has_backup; self.error = None;
                if self.state.muted { self.level_db = -60.0; self.peak_db = -60.0; }
                self.refresh_curves();
                true
            }
            DeviceEvent::Disconnected(m) => {
                self.connected = false; self.level_db = -60.0; self.peak_db = -60.0;
                self.error = Some(m.into()); self.status = "Microphone disconnected".into(); true
            }
            DeviceEvent::RegisterChanged(a, v) => {
                if self.state.apply_reg(a, v) { self.refresh_curves(); }
                if self.state.muted { self.level_db = -60.0; self.peak_db = -60.0; }
                true
            }
            DeviceEvent::LevelMeter(db) => {
                if self.state.muted { return false; }
                self.level_db = db.clamp(-60.0, 0.0);
                self.peak_db = (self.peak_db - 0.8).max(self.level_db);
                true
            }
            DeviceEvent::Status(s) => { self.status = s.into(); self.error = None; true }
            DeviceEvent::Error(e) => { self.error = Some(e.into()); true }
        }
    }

    fn reset_bipolar(&mut self, id: Slider) {
        let b = match id {
            Slider::ToneGain(i) => &mut self.state.tone_bands[i],
            Slider::EqGain(i) if !matches!(self.state.eq_bands[i].filter_type, FilterType::HighPass | FilterType::LowPass) => &mut self.state.eq_bands[i],
            _ => return,
        };
        if !b.enabled || b.gain_db.abs() >= 0.05 {
            b.gain_db = 0.0; b.enabled = true;
            let band = *b;
            self.device.send(DeviceCommand::WriteBand(band));
            self.refresh_curves();
        }
    }

    fn set_slider_x(&mut self, id: Slider, x: Pixels) -> bool {
        let Some(b) = self.bounds.borrow().get(&id).copied() else { return false };
        let w = f32::from(b.size.width);
        if w <= 1.0 { return false; }
        let t = (f32::from(x - b.origin.x) / w).clamp(0.0, 1.0);
        let snap = |t: f32| if (t - 0.5).abs() < 0.018 { 0.0 } else { ((-12.0 + t * 24.0) * 2.0).round() / 2.0 };
        match id {
            Slider::ToneGain(i) => {
                let db = snap(t);
                if !self.state.tone_bands[i].enabled || (self.state.tone_bands[i].gain_db - db).abs() >= 0.05 {
                    self.state.tone_bands[i].gain_db = db; self.state.tone_bands[i].enabled = true;
                    self.device.send(DeviceCommand::WriteBand(self.state.tone_bands[i]));
                    self.refresh_curves(); return true;
                }
            }
            Slider::MicVol => { let v = (t * 100.0).round() as u16; if self.state.mic_vol != v { self.state.mic_vol = v; self.device.send(DeviceCommand::WriteReg(REG_MIC_VOL, v)); return true; } }
            Slider::HpVol => { let v = (t * 100.0).round() as u16; if self.state.hp_vol != v { self.state.hp_vol = v; self.device.send(DeviceCommand::WriteReg(REG_HP_VOL, v)); return true; } }
            Slider::NcLevel => {
                let (v, mut ch) = ((t * 40.0).round() as u16, false);
                if !self.state.nc_enabled { self.state.nc_enabled = true; self.device.send(DeviceCommand::WriteReg(REG_NC_EN, 1)); ch = true; }
                if self.state.nc_level != v { self.state.nc_level = v; self.device.send(DeviceCommand::WriteReg(REG_NC_LEVEL, nc_level_to_raw(v))); ch = true; }
                return ch;
            }
            Slider::EqFreq(i) => {
                let f = log_t_to_freq(t);
                if !self.state.eq_bands[i].enabled || self.state.eq_bands[i].freq_hz != f {
                    self.state.eq_bands[i].enabled = true; self.state.eq_bands[i].freq_hz = f;
                    self.device.send(DeviceCommand::WriteBand(self.state.eq_bands[i]));
                    self.refresh_curves(); return true;
                }
            }
            Slider::EqGain(i) if !matches!(self.state.eq_bands[i].filter_type, FilterType::HighPass | FilterType::LowPass) => {
                let db = snap(t);
                if !self.state.eq_bands[i].enabled || (self.state.eq_bands[i].gain_db - db).abs() >= 0.05 {
                    self.state.eq_bands[i].enabled = true; self.state.eq_bands[i].gain_db = db;
                    self.device.send(DeviceCommand::WriteBand(self.state.eq_bands[i]));
                    self.refresh_curves(); return true;
                }
            }
            Slider::EqQ(i) => {
                let q = ((0.1 + t * 9.9) * 10.0).round() / 10.0;
                if !self.state.eq_bands[i].enabled || (self.state.eq_bands[i].q - q).abs() >= 0.05 {
                    self.state.eq_bands[i].enabled = true; self.state.eq_bands[i].q = q;
                    self.device.send(DeviceCommand::WriteBand(self.state.eq_bands[i]));
                    self.refresh_curves(); return true;
                }
            }
            Slider::CompThresh => {
                let (db, mut ch) = ((-40.0 + t * 40.0).round(), false);
                if !self.state.comp_enabled { self.state.comp_enabled = true; self.device.send(DeviceCommand::WriteReg(REG_COMP_EN, 1)); ch = true; }
                if (self.state.comp_thresh_db - db).abs() >= 0.5 { self.state.comp_thresh_db = db; self.device.send(DeviceCommand::WriteReg(REG_COMP_THRESH, db_to_raw(db))); ch = true; }
                return ch;
            }
            Slider::LimThresh => {
                let (db, mut ch) = ((-40.0 + t * 40.0).round(), false);
                if !self.state.lim_enabled { self.state.lim_enabled = true; self.device.send(DeviceCommand::WriteReg(REG_LIM_EN, 1)); ch = true; }
                if (self.state.lim_thresh_db - db).abs() >= 0.5 { self.state.lim_thresh_db = db; self.device.send(DeviceCommand::WriteReg(REG_LIM_THRESH, db_to_raw(db))); ch = true; }
                return ch;
            }
            Slider::LightBright => {
                let (v, mut ch) = ((t * 100.0).round() as u16, false);
                if !self.state.light_enabled { self.state.light_enabled = true; self.device.send(DeviceCommand::WriteReg(REG_LIGHT_EN, 1)); ch = true; }
                if self.state.light_brightness != v { self.state.light_brightness = v; self.device.send(DeviceCommand::WriteReg(REG_LIGHT_BRIGHT, v)); ch = true; }
                return ch;
            }
            _ => {}
        }
        false
    }

    fn apply_preset(&mut self, name: &str, gains: [f32; 3]) {
        for (i, g) in gains.into_iter().enumerate() {
            self.state.tone_bands[i].enabled = true; self.state.tone_bands[i].gain_db = g;
            self.device.send(DeviceCommand::WriteBand(self.state.tone_bands[i]));
        }
        self.refresh_curves();
        self.status = format!("Applied '{name}' ({:+.1} / {:+.1} / {:+.1} dB)", gains[0], gains[1], gains[2]).into();
    }

    fn slider(&self, id: Slider, frac: f32, bipolar: bool, enabled: bool, interactive: bool, accent: u32, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        let (f, bmap, dragging) = (frac.clamp(0.0, 1.0), self.bounds.clone(), interactive && self.drag == Some(id));
        let (fl, fw) = if bipolar { if f >= 0.5 { (0.5, f - 0.5) } else { (f, 0.5 - f) } } else { (0.0, f) };
        let (th, tt, ts, halo) = if compact { (4.0, 9.0, 14.0, 24.0) } else { (5.0, 9.5, 16.0, 26.0) };
        let at_zero = bipolar && (f - 0.5).abs() < 0.015;
        let fill = if enabled && interactive { rgba(alpha_hex(accent, 0xFF)) } else { rgba(0xEBEBF538) };

        div().id(("sl", id.key())).flex_1().h(px(if compact { 22.0 } else { 24.0 })).px(px(8.0))
            .when(interactive, |d| d.cursor_pointer().on_mouse_down(MouseButton::Left, cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                if bipolar && ev.click_count >= 2 { this.reset_bipolar(id); } else { this.drag = Some(id); this.set_slider_x(id, ev.position.x); }
                cx.stop_propagation(); cx.notify();
            })))
            .when(!interactive, |d| d.opacity(0.35))
            .child(
                div().relative().size_full()
                    .child(canvas(move |b, _, _| { bmap.borrow_mut().insert(id, b); }, |_, _, _, _| {}).absolute().inset_0())
                    .child(div().absolute().top(px(tt)).left_0().right_0().h(px(th)).rounded_full().bg(rgba(0xFFFFFF18)).border_1().border_color(rgba(0x0000004D)))
                    .when(bipolar, |d| d.child(div().absolute().top(px(tt - 7.5)).left(relative(0.5)).ml(px(-0.75)).w(px(1.5)).h(px(th + 15.0)).rounded_full().bg(rgba(if at_zero && enabled { 0xFFFFFF78 } else { 0xFFFFFF2A }))))
                    .child(div().absolute().top(px(tt)).left(relative(fl)).w(relative(fw)).h(px(th)).rounded_full().bg(fill))
                    .when(dragging && enabled, |d| d.child(div().absolute().top(px(4.0 - (halo - ts) * 0.5)).left(relative(f)).ml(px(-halo * 0.5)).size(px(halo)).rounded_full().bg(rgba(alpha_hex(accent, 0x3D)))))
                    .child(div().absolute().top(px(4.0)).left(relative(f)).ml(px(-ts * 0.5)).size(px(ts)).rounded_full().bg(rgb(if enabled && interactive { 0xFFFFFF } else { 0xA8ADB8 })).border_1().border_color(rgba(if dragging && enabled { alpha_hex(accent, 0x99) } else { 0x00000028 })).shadow(thumb_shadows())),
            ).into_any_element()
    }

    fn value_pill(&self, id: Slider, text: String, width: f32, accent: u32, neutral: bool) -> AnyElement {
        let dragging = self.drag == Some(id);
        div().w(px(width)).h(px(21.0)).flex_shrink_0().px(px(6.0)).rounded(px(6.0)).flex().items_center().justify_end().whitespace_nowrap()
            .text_size(px(11.0)).font_weight(if dragging { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
            .bg(rgba(if dragging { alpha_hex(accent, 0x26) } else { 0x0000003D })).border_1().border_color(rgba(if dragging { alpha_hex(accent, 0x7A) } else { HAIRLINE_ROW }))
            .text_color(if dragging { rgb(0xFFFFFF) } else if neutral { rgba(TEXT_SEC) } else { rgb(TEXT_PRI) }).child(text).into_any_element()
    }

    fn toggle(&self, id: SharedString, on: bool, accent: u32, f: impl Fn(&mut Self) + 'static, cx: &mut Context<Self>) -> AnyElement {
        div().id(id).w(px(34.0)).h(px(20.0)).flex_shrink_0().rounded_full().p(px(1.0)).cursor_pointer()
            .bg(if on { rgb(accent) } else { rgba(0x78788052) }).border_1().border_color(rgba(if on { 0xFFFFFF22 } else { 0xFFFFFF16 })).hover(|s| s.border_color(rgba(0xFFFFFF38)))
            .flex().items_center().when(on, |d| d.justify_end()).when(!on, |d| d.justify_start())
            .on_click(cx.listener(move |this, _, _, cx| { f(this); cx.notify(); }))
            .child(div().size(px(16.0)).rounded_full().bg(rgb(0xFFFFFF)).shadow(thumb_shadows())).into_any_element()
    }

    fn pill(&self, id: SharedString, label: SharedString, h: f32, tinted: Option<u32>, f: impl Fn(&mut Self) + 'static, cx: &mut Context<Self>) -> AnyElement {
        let (bg, bd, fg) = match tinted { Some(c) => (rgba(alpha_hex(c, 0x26)), rgba(alpha_hex(c, 0x70)), rgb(c)), None => (rgb(BG_CONTROL), rgba(HAIRLINE), rgb(TEXT_PRI)) };
        div().id(id).h(px(h)).flex_shrink_0().px(px(11.0)).rounded_full().flex().items_center().justify_center().whitespace_nowrap().cursor_pointer()
            .text_size(px(11.5)).font_weight(FontWeight::MEDIUM).bg(bg).border_1().border_color(bd).text_color(fg)
            .hover(|s| s.bg(if let Some(c) = tinted { rgba(alpha_hex(c, 0x38)) } else { rgb(BG_HOVER) })).active(|s| s.opacity(0.82))
            .on_click(cx.listener(move |this, _, _, cx| { f(this); cx.notify(); })).child(label).into_any_element()
    }

    fn control_row(&self, tog: Option<AnyElement>, label: &str, lw: f32, id: Slider, frac: f32, on: bool, accent: u32, val: String, vw: f32, compact: bool, cx: &mut Context<Self>) -> AnyElement {
        div().h(px(if compact { 34.0 } else { 38.0 })).px(px(if compact { 10.0 } else { 12.0 })).rounded(px(9.0))
            .bg(rgb(BG_ROW)).border_1().border_color(rgba(HAIRLINE_ROW)).flex().items_center().gap(px(if compact { 8.0 } else { 10.0 }))
            .when_some(tog, |d, el| d.child(el))
            .child(div().w(px(lw)).flex_shrink_0().whitespace_nowrap().text_size(px(if compact { 11.5 } else { 12.0 })).font_weight(FontWeight::MEDIUM).text_color(if on { rgb(TEXT_PRI) } else { rgba(TEXT_MUT) }).child(label.to_string()))
            .child(self.slider(id, frac, false, on, true, accent, compact, cx))
            .child(self.value_pill(id, val, vw, accent, !on))
            .into_any_element()
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> AnyElement {
        let muted = self.state.muted;
        div().h(px(66.0)).flex_shrink_0().flex().items_center().justify_between().gap_4().px_5()
            .bg(linear_gradient(180.0, linear_color_stop(rgb(0x151820), 0.0), linear_color_stop(rgb(BG_HEADER), 1.0)))
            .border_b_1().border_color(rgba(HAIRLINE))
            .child(
                div().flex().items_center().gap(px(12.0))
                    .child(img(self.logo.clone()).h(px(42.0)).w(px(154.0)).flex_shrink_0().object_fit(ObjectFit::Contain))
                    .child(div().h(px(22.0)).px(px(9.0)).rounded_full().bg(rgb(BG_ROW)).border_1().border_color(rgba(HAIRLINE_ROW)).flex().items_center().gap(px(6.0)).whitespace_nowrap()
                        .child(div().size(px(6.5)).rounded_full().bg(rgb(if self.connected { SYS_GREEN } else { SYS_RED })))
                        .child(div().text_size(px(10.5)).font_weight(FontWeight::MEDIUM).text_color(rgba(TEXT_SEC)).child(if self.connected { format!("FW {}", self.info.firmware) } else { "Offline".into() }))),
            )
            .child(
                div().h(px(32.0)).p(px(3.0)).rounded(px(9.0)).bg(rgb(BG_WELL)).border_1().border_color(rgba(HAIRLINE)).flex().items_center().gap(px(2.0))
                    .children([(Tab::General, "General"), (Tab::Equalizer, "Equalizer")].into_iter().map(|(tab, label)| {
                        let active = self.tab == tab;
                        div().id(SharedString::from(format!("tab-{label}"))).w(px(108.0)).h_full().rounded(px(6.5)).flex().items_center().justify_center().cursor_pointer()
                            .text_size(px(12.0)).font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                            .when(active, |d| d.bg(rgb(0x2E323D)).text_color(rgb(0xFFFFFF)).border_1().border_color(rgba(0xFFFFFF22)).shadow(vec![BoxShadow::new(px(0.0), px(1.0), rgba(0x00000052).into()).blur_radius(px(2.5))]))
                            .when(!active, |d| d.text_color(rgba(TEXT_SEC)).hover(|s| s.text_color(rgb(TEXT_PRI)).bg(rgba(0xFFFFFF0A))))
                            .on_click(cx.listener(move |this, _, _, cx| { if this.tab != tab { this.tab = tab; this.drag = None; cx.notify(); } }))
                            .child(label)
                    })),
            )
            .child(
                div().flex().items_center().gap(px(8.0))
                    .child(self.pill("btn-mute".into(), if muted { "● Muted" } else { "● Live" }.into(), 28.0, Some(if muted { SYS_RED } else { SYS_GREEN }), |t| {
                        t.state.muted = !t.state.muted;
                        if t.state.muted { t.level_db = -60.0; t.peak_db = -60.0; }
                        t.device.send(DeviceCommand::WriteReg(REG_MUTE, u16::from(t.state.muted)));
                    }, cx))
                    .child(self.pill("btn-refresh".into(), "Refresh".into(), 28.0, None, |t| t.device.send(DeviceCommand::RefreshAll), cx))
                    .when(self.has_backup, |d| d.child(self.pill("btn-restore".into(), "Restore".into(), 28.0, Some(SYS_AMBER), |t| t.device.send(DeviceCommand::RestoreBackup), cx))),
            ).into_any_element()
    }

    fn general_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let (level_db, peak_db, muted) = (self.level_db, self.peak_db, self.state.muted);
        let (mf, pf) = (((level_db + 60.0) / 60.0).clamp(0.0, 1.0), ((peak_db + 60.0) / 60.0).clamp(0.0, 1.0));
        let rcol = if level_db > -6.0 { SYS_RED } else if level_db > -18.0 { SYS_AMBER } else { TEXT_PRI };
        const PRESETS: [(&str, &str, [f32; 3]); 6] = [
            ("Flat", "0 dB", [0.0, 0.0, 0.0]), ("Cut", "-4 dB", [-4.0, 0.0, 1.0]), ("Warm", "+3 dB", [3.0, 0.0, 0.5]),
            ("Podcast", "+6 dB", [6.0, -1.0, 1.5]), ("Deep", "+9 dB", [9.0, 0.0, 0.0]), ("Max", "+12 dB", [12.0, 0.0, 0.0]),
        ];
        let matched = PRESETS.iter().position(|(_, _, g)| (0..3).all(|i| self.state.tone_bands[i].enabled && (self.state.tone_bands[i].gain_db - g[i]).abs() < 0.25));
        let active_rgb = RGB_COLORS.iter().find(|(c, _, _)| *c == self.state.light_color).copied().unwrap_or(RGB_COLORS[0]);
        let rgb_acc = if active_rgb.0 == 0 { SYS_CYAN } else { active_rgb.2 };

        div().flex().flex_col().gap(px(14.0))
            .child(
                card().p(px(15.0)).gap(px(11.0))
                    .child(div().h(px(20.0)).flex().items_center().justify_between()
                        .child(div().flex().items_center().gap(px(10.0))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("Input & Monitoring"))
                            .child(if muted {
                                div().px(px(6.0)).py(px(1.0)).rounded(px(4.0)).bg(rgba(alpha_hex(SYS_RED, 0x26))).border_1().border_color(rgba(alpha_hex(SYS_RED, 0x59))).text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(SYS_RED)).child("MUTED")
                            } else {
                                div().text_size(px(11.0)).font_weight(FontWeight::SEMIBOLD).text_color(rgb(rcol)).child(format!("{level_db:5.1} dB"))
                            }))
                        .child(div().flex().items_center().gap(px(8.0)).whitespace_nowrap()
                            .child(div().text_size(px(11.5)).text_color(rgba(TEXT_SEC)).child("Direct Monitor"))
                            .child(self.toggle("t-mon".into(), self.state.direct_monitor, SYS_BLUE, |t| {
                                t.state.direct_monitor = !t.state.direct_monitor;
                                t.device.send(DeviceCommand::WriteReg(REG_MONITOR, if t.state.direct_monitor { 2000 } else { 3000 }));
                            }, cx))))
                    .child(div().flex().flex_col().gap(px(3.0))
                        .child(div().w_full().h(px(11.0)).p(px(2.0)).rounded(px(5.5)).bg(rgb(BG_WELL)).border_1().border_color(rgba(HAIRLINE))
                            .child(canvas(|_, _, _| {}, move |b, _, win, _| {
                                let (x0, y0, w, h) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
                                if w <= 8.0 || h <= 1.0 { return; }
                                const SEGS: usize = 48;
                                let (gap, sw) = (2.0_f32, (w - 2.0 * (SEGS as f32 - 1.0)) / SEGS as f32);
                                let pi = ((pf * SEGS as f32).floor() as usize).min(SEGS - 1);
                                for i in 0..SEGS {
                                    let sf = (i as f32 + 0.5) / SEGS as f32;
                                    let z = if -60.0 + sf * 60.0 <= -18.0 { SYS_GREEN } else if -60.0 + sf * 60.0 <= -6.0 { SYS_AMBER } else { SYS_RED };
                                    let col = if !muted && (sf <= mf || (pf > 0.02 && i == pi)) { rgba(alpha_hex(z, 0xFF)) } else if muted { rgba(0xEBEBF510) } else { rgba(alpha_hex(z, 0x18)) };
                                    win.paint_quad(quad(Bounds { origin: point(px(x0 + i as f32 * (sw + gap)), px(y0)), size: size(px(sw), px(h)) }, px(1.5), col, px(0.0), gpui::transparent_black(), Default::default()));
                                }
                                if !muted && pf > 0.02 {
                                    win.paint_quad(quad(Bounds { origin: point(px((x0 + pf * w - 1.0).clamp(x0, x0 + w - 2.0)), px(y0)), size: size(px(2.0), px(h)) }, px(1.0), rgb(if peak_db > -1.5 { SYS_RED } else { 0xFFFFFF }), px(0.0), gpui::transparent_black(), Default::default()));
                                }
                            }).size_full()))
                        .child(div().relative().w_full().h(px(11.0)).text_size(px(9.0)).text_color(rgba(if muted { 0xEBEBF528 } else { 0xEBEBF55C }))
                            .child(div().absolute().left_0().child("-60 dB"))
                            .child(div().absolute().left(relative(0.40)).ml(px(-14.0)).w(px(28.0)).text_center().child("-36"))
                            .child(div().absolute().left(relative(0.70)).ml(px(-14.0)).w(px(28.0)).text_center().child("-18"))
                            .child(div().absolute().left(relative(0.90)).ml(px(-10.0)).w(px(20.0)).text_center().child("-6"))
                            .child(div().absolute().right_0().text_color(rgba(if muted { 0xEBEBF528 } else { 0xFF453AA6 })).child("0 dB"))))
                    .child(div().flex().gap(px(12.0))
                        .child(div().flex_1().child(self.control_row(None, "Mic Gain", 74.0, Slider::MicVol, self.state.mic_vol as f32 / 100.0, true, SYS_GREEN, format!("{}%", self.state.mic_vol), 48.0, false, cx)))
                        .child(div().flex_1().child(self.control_row(None, "Headphones", 74.0, Slider::HpVol, self.state.hp_vol as f32 / 100.0, true, SYS_BLUE, format!("{}%", self.state.hp_vol), 48.0, false, cx)))),
            )
            .child(
                card().p(px(15.0)).gap(px(10.0))
                    .child(div().flex().items_center().justify_between()
                        .child(div().flex().items_center().gap(px(8.0))
                            .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("Tone & Bass"))
                            .child(div().text_size(px(10.5)).text_color(rgba(TEXT_MUT)).child("3-Band Hardware DSP")))
                        .child(self.pill("btn-flat".into(), "Flatten".into(), 24.0, None, |t| t.apply_preset("Flat", [0.0, 0.0, 0.0]), cx)))
                    .child(div().flex().flex_col().gap(px(7.0)).children((0..3).map(|i| {
                        let (b, acc, bass) = (self.state.tone_bands[i], [SYS_AMBER, SYS_CYAN, SYS_BLUE][i], i == 0);
                        div().h(px(40.0)).px(px(12.0)).rounded(px(10.0)).bg(rgb(if bass && b.enabled { BG_BASS_ROW } else { BG_ROW }))
                            .border_1().border_color(rgba(if bass && b.enabled { BORDER_BASS } else { HAIRLINE_ROW })).flex().items_center().gap(px(10.0))
                            .child(self.toggle(format!("t-en-{i}").into(), b.enabled, acc, move |t| {
                                t.state.tone_bands[i].enabled = !t.state.tone_bands[i].enabled;
                                t.device.send(DeviceCommand::WriteBand(t.state.tone_bands[i])); t.refresh_curves();
                            }, cx))
                            .child(div().w(px(104.0)).flex_shrink_0().flex().items_center().gap(px(6.0)).whitespace_nowrap()
                                .child(div().text_size(px(12.0)).font_weight(FontWeight::SEMIBOLD).text_color(if !b.enabled { rgba(TEXT_MUT) } else if bass { rgb(SYS_AMBER) } else { rgb(TEXT_PRI) }).child(TONE_LABELS[i]))
                                .child(div().text_size(px(10.5)).text_color(rgba(TEXT_MUT)).child(format!("{} Hz", b.freq_hz))))
                            .child(self.slider(Slider::ToneGain(i), (b.gain_db + 12.0) / 24.0, true, b.enabled, true, acc, false, cx))
                            .child(self.value_pill(Slider::ToneGain(i), format!("{:+.1} dB", b.gain_db), 60.0, acc, !b.enabled || b.gain_db.abs() < 0.05))
                            .child(div().w(px(50.0)).h(px(23.0)).flex_shrink_0().rounded(px(7.0)).bg(rgb(BG_CONTROL)).border_1().border_color(rgba(HAIRLINE)).flex().overflow_hidden()
                                .children([("td", "−", -1.0_f32), ("ti", "+", 1.0_f32)].into_iter().enumerate().map(|(k, (pfx, sym, step))| {
                                    div().flex_1().flex().items_center().when(k == 1, |d| d.border_l_1().border_color(rgba(HAIRLINE)))
                                        .child(div().id(SharedString::from(format!("{pfx}-{i}"))).size_full().flex().items_center().justify_center().cursor_pointer().text_size(px(12.0)).hover(|s| s.bg(rgb(BG_HOVER))).active(|s| s.opacity(0.75))
                                            .on_click(cx.listener(move |t, _, _, cx| {
                                                let next = (t.state.tone_bands[i].gain_db + step).clamp(-12.0, 12.0);
                                                if !t.state.tone_bands[i].enabled || (t.state.tone_bands[i].gain_db - next).abs() >= 0.05 {
                                                    t.state.tone_bands[i].gain_db = next; t.state.tone_bands[i].enabled = true;
                                                    t.device.send(DeviceCommand::WriteBand(t.state.tone_bands[i])); t.refresh_curves(); cx.notify();
                                                }
                                            })).child(sym))
                                })))
                    })))
                    .child(div().h(px(34.0)).p(px(2.5)).rounded(px(9.0)).bg(rgb(BG_WELL)).border_1().border_color(rgba(HAIRLINE_ROW)).flex().items_center()
                        .children(PRESETS.into_iter().enumerate().map(|(idx, (name, sub, g))| {
                            let active = matched == Some(idx);
                            div().flex_1().h_full().flex().items_center()
                                .when(idx > 0 && !active && matched != Some(idx - 1), |d| d.child(div().w(px(1.0)).h(px(14.0)).bg(rgba(0xFFFFFF16))))
                                .child(div().id(SharedString::from(format!("p-{name}"))).flex_1().h_full().rounded(px(6.5)).flex().items_center().justify_center().gap(px(5.0)).cursor_pointer()
                                    .when(active, |d| d.bg(rgba(alpha_hex(SYS_AMBER, 0x26))).border_1().border_color(rgba(alpha_hex(SYS_AMBER, 0x6B))).shadow(vec![BoxShadow::new(px(0.0), px(1.0), rgba(0x00000048).into()).blur_radius(px(2.5))]))
                                    .when(!active, |d| d.hover(|s| s.bg(rgba(0xFFFFFF0C)))).active(|s| s.opacity(0.82))
                                    .on_click(cx.listener(move |t, _, _, cx| { t.apply_preset(name, g); cx.notify(); }))
                                    .child(div().text_size(px(11.0)).font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM }).text_color(if active { rgb(SYS_AMBER) } else { rgb(TEXT_PRI) }).child(name))
                                    .child(div().text_size(px(9.5)).text_color(if active { rgb(TEXT_PRI) } else { rgba(TEXT_MUT) }).child(sub)))
                        }))),
            )
            .child(
                div().flex().items_stretch().gap(px(14.0))
                    .child(card().flex_1().p(px(14.0)).gap(px(8.0))
                        .child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("Audio Processing"))
                        .child(self.control_row(Some(self.toggle("t-nc".into(), self.state.nc_enabled, SYS_CYAN, |t| { t.state.nc_enabled = !t.state.nc_enabled; t.device.send(DeviceCommand::WriteReg(REG_NC_EN, u16::from(t.state.nc_enabled))); }, cx)), "Noise Cancel", 82.0, Slider::NcLevel, self.state.nc_level as f32 / 40.0, self.state.nc_enabled, SYS_CYAN, format!("{}/40", self.state.nc_level), 54.0, true, cx))
                        .child(self.control_row(Some(self.toggle("t-comp".into(), self.state.comp_enabled, SYS_GREEN, |t| { t.state.comp_enabled = !t.state.comp_enabled; t.device.send(DeviceCommand::WriteReg(REG_COMP_EN, u16::from(t.state.comp_enabled))); }, cx)), "Compressor", 82.0, Slider::CompThresh, ((self.state.comp_thresh_db + 40.0) / 40.0).clamp(0.0, 1.0), self.state.comp_enabled, SYS_GREEN, format!("{:.1} dB", self.state.comp_thresh_db), 54.0, true, cx))
                        .child(self.control_row(Some(self.toggle("t-lim".into(), self.state.lim_enabled, SYS_AMBER, |t| { t.state.lim_enabled = !t.state.lim_enabled; t.device.send(DeviceCommand::WriteReg(REG_LIM_EN, u16::from(t.state.lim_enabled))); }, cx)), "Limiter", 82.0, Slider::LimThresh, ((self.state.lim_thresh_db + 40.0) / 40.0).clamp(0.0, 1.0), self.state.lim_enabled, SYS_AMBER, format!("{:.1} dB", self.state.lim_thresh_db), 54.0, true, cx)))
                    .child(card().flex_1().p(px(14.0)).justify_between().gap(px(8.0))
                        .child(div().flex().items_center().justify_between()
                            .child(div().flex().items_center().gap(px(6.0)).whitespace_nowrap().child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("RGB Light")).child(div().text_size(px(10.5)).text_color(rgba(TEXT_SEC)).child(format!("• {}", active_rgb.1))))
                            .child(div().flex().items_center().gap(px(10.0)).whitespace_nowrap()
                                .child(div().flex().items_center().gap(px(6.0)).child(div().text_size(px(10.5)).text_color(rgba(TEXT_SEC)).child("Mute Link"))
                                    .child(self.toggle("t-link".into(), self.state.light_linkage, SYS_CYAN, |t| { t.state.light_linkage = !t.state.light_linkage; t.device.send(DeviceCommand::WriteReg(REG_LIGHT_LINK, u16::from(t.state.light_linkage))); }, cx)))
                                .child(self.toggle("t-rgb".into(), self.state.light_enabled, SYS_CYAN, |t| { t.state.light_enabled = !t.state.light_enabled; t.device.send(DeviceCommand::WriteReg(REG_LIGHT_EN, u16::from(t.state.light_enabled))); }, cx))))
                        .child(self.control_row(None, "Brightness", 72.0, Slider::LightBright, self.state.light_brightness as f32 / 100.0, self.state.light_enabled, rgb_acc, format!("{}%", self.state.light_brightness), 46.0, true, cx))
                        .child(div().h(px(40.0)).px(px(10.0)).rounded(px(9.0)).bg(rgb(BG_ROW)).border_1().border_color(rgba(HAIRLINE_ROW)).when(!self.state.light_enabled, |d| d.opacity(0.48)).flex().items_center().justify_between()
                            .children(RGB_COLORS.into_iter().map(|(code, _, hex)| {
                                let (sel, rc) = (self.state.light_color == code, if code == 0 { 0xFFFFFF } else if code >= 8 { SYS_CYAN } else { hex });
                                let orb = div().size(px(18.0)).rounded_full().border_1().border_color(rgba(0xFFFFFF33));
                                let orb = match code {
                                    8 => orb.bg(linear_gradient(135.0, linear_color_stop(rgb(SYS_RED), 0.0), linear_color_stop(rgb(SYS_CYAN), 1.0))),
                                    9 => orb.bg(linear_gradient(135.0, linear_color_stop(rgb(0xBF5AF2), 0.0), linear_color_stop(rgb(SYS_BLUE), 1.0))),
                                    _ => orb.bg(rgb(hex)),
                                };
                                div().id(("rgb", code as usize)).size(px(26.0)).p(px(2.0)).rounded_full().flex().items_center().justify_center().cursor_pointer()
                                    .border_2().border_color(if sel { rgb(rc) } else { gpui::transparent_black().into() }).hover(|s| s.border_color(if sel { rgb(rc) } else { rgba(0xFFFFFF4D) })).active(|s| s.opacity(0.82))
                                    .on_click(cx.listener(move |t, _, _, cx| {
                                        if !t.state.light_enabled { t.state.light_enabled = true; t.device.send(DeviceCommand::WriteReg(REG_LIGHT_EN, 1)); }
                                        t.state.light_color = code; t.device.send(DeviceCommand::WriteReg(REG_LIGHT_COLOR, code)); cx.notify();
                                    })).child(orb)
                            })))),
            ).into_any_element()
    }

    fn equalizer_tab(&self, cx: &mut Context<Self>) -> AnyElement {
        let (tone_c, comb_c, tone_b, eq_b, custom_on) = (self.tone_curve, self.combined_curve, self.state.tone_bands, self.state.eq_bands, self.state.eq_mode == 20);
        const TICKS: [(f32, &str, bool); 10] = [
            (20.0, "20", false), (50.0, "50", false), (100.0, "100", true), (250.0, "250", false), (500.0, "500", false),
            (1000.0, "1k", true), (2000.0, "2k", false), (5000.0, "5k", false), (10000.0, "10k", true), (20000.0, "20k", false),
        ];

        div().flex().flex_col().gap(px(14.0))
            .child(card().p(px(14.0)).gap(px(8.0))
                .child(div().flex().justify_between().items_center()
                    .child(div().flex().items_center().gap(px(8.0)).child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("Frequency Response")).child(div().text_size(px(10.5)).text_color(rgba(TEXT_MUT)).child("20 Hz – 20 kHz • ±15 dB")))
                    .child(div().flex().gap(px(14.0)).text_size(px(10.5)).text_color(rgba(TEXT_SEC))
                        .child(div().flex().items_center().gap(px(5.0)).child(div().size(px(7.0)).rounded_full().bg(rgb(SYS_AMBER))).child("3-Band Tone"))
                        .child(div().flex().items_center().gap(px(5.0)).child(div().size(px(7.0)).rounded_full().bg(rgb(SYS_CYAN))).child("Combined DSP"))))
                .child(div().relative().w_full().h(px(176.0)).rounded(px(10.0)).bg(rgb(BG_WELL)).border_1().border_color(rgba(HAIRLINE)).overflow_hidden()
                    .child(canvas(|_, _, _| {}, move |b, _, win, _| {
                        let (x0, y0, w, h) = (f32::from(b.origin.x), f32::from(b.origin.y), f32::from(b.size.width), f32::from(b.size.height));
                        if w <= 24.0 || h <= 24.0 { return; }
                        let (px0, py0, pw, ph) = (x0 + 12.0, y0 + 12.0, w - 24.0, h - 24.0);
                        let dy = |db: f32| py0 + (0.5 - db.clamp(-15.0, 15.0) / 30.0) * ph;
                        for &(hz, _, maj) in &TICKS[1..9] {
                            win.paint_quad(quad(Bounds { origin: point(px(px0 + freq_to_log_t(hz) * pw), px(y0)), size: size(px(1.0), px(h)) }, px(0.0), rgba(if maj { 0xFFFFFF16 } else { 0xFFFFFF0B }), px(0.0), gpui::transparent_black(), Default::default()));
                        }
                        for &db in &[-12.0_f32, -6.0, 0.0, 6.0, 12.0] {
                            win.paint_quad(quad(Bounds { origin: point(px(x0), px(dy(db))), size: size(px(w), px(1.0)) }, px(0.0), rgba(if db == 0.0 { 0xFFFFFF30 } else { 0xFFFFFF0E }), px(0.0), gpui::transparent_black(), Default::default()));
                        }
                        let fill_c = |c: &[(f32, f32); CURVE_POINTS]| { let mut p = PathBuilder::fill(); p.move_to(point(px(px0), px(dy(0.0)))); for &(t, db) in c { p.line_to(point(px(px0 + t * pw), px(dy(db)))); } p.line_to(point(px(px0 + pw), px(dy(0.0)))); p.close(); p.build().ok() };
                        let stroke_c = |c: &[(f32, f32); CURVE_POINTS], sw: f32| { let mut p = PathBuilder::stroke(px(sw)); for (i, &(t, db)) in c.iter().enumerate() { let pt = point(px(px0 + t * pw), px(dy(db))); if i == 0 { p.move_to(pt); } else { p.line_to(pt); } } p.build().ok() };
                        if let Some(p) = fill_c(&tone_c) { win.paint_path(p, rgba(0xFF9F0A14)); }
                        if let Some(p) = fill_c(&comb_c) { win.paint_path(p, linear_gradient(180.0, linear_color_stop(rgba(0x32D2FF36), 0.0), linear_color_stop(rgba(0x0A84FF0C), 1.0))); }
                        for (c, sw, col) in [(&tone_c, 4.5, rgba(0xFF9F0A1F)), (&tone_c, 1.8, rgba(0xFF9F0AE0)), (&comb_c, 6.0, rgba(0x32D2FF22)), (&comb_c, 2.2, rgba(alpha_hex(SYS_CYAN, 0xFF)))] {
                            if let Some(p) = stroke_c(c, sw) { win.paint_path(p, col); }
                        }
                        for (i, band) in eq_b.iter().enumerate().filter(|(_, band)| band.enabled) {
                            let (col, bx, by) = (if i <= 1 { SYS_AMBER } else { SYS_CYAN }, px0 + freq_to_log_t(band.freq_hz as f32) * pw, match band.filter_type { FilterType::HighPass | FilterType::LowPass => dy(0.0), _ => dy(band.gain_db) });
                            win.paint_quad(quad(Bounds { origin: point(px(bx - 5.5), px(by - 5.5)), size: size(px(11.0), px(11.0)) }, px(5.5), rgba(alpha_hex(col, 0x26)), px(0.0), gpui::transparent_black(), Default::default()));
                            win.paint_quad(quad(Bounds { origin: point(px(bx - 3.5), px(by - 3.5)), size: size(px(7.0), px(7.0)) }, px(3.5), rgba(alpha_hex(col, 0xD8)), px(1.0), rgba(0xFFFFFFCC), Default::default()));
                        }
                        for (i, band) in tone_b.iter().enumerate() {
                            let (col, bx, by) = ([SYS_AMBER, SYS_CYAN, SYS_BLUE][i], px0 + freq_to_log_t(band.freq_hz as f32) * pw, dy(band.gain_db));
                            if band.enabled {
                                win.paint_quad(quad(Bounds { origin: point(px(bx - 10.0), px(by - 10.0)), size: size(px(20.0), px(20.0)) }, px(10.0), rgba(alpha_hex(col, 0x24)), px(0.0), gpui::transparent_black(), Default::default()));
                                win.paint_quad(quad(Bounds { origin: point(px(bx - 6.5), px(by - 6.5)), size: size(px(13.0), px(13.0)) }, px(6.5), rgba(alpha_hex(col, 0x4A)), px(0.0), gpui::transparent_black(), Default::default()));
                                win.paint_quad(quad(Bounds { origin: point(px(bx - 4.5), px(by - 4.5)), size: size(px(9.0), px(9.0)) }, px(4.5), rgb(col), px(1.5), rgb(0xFFFFFF), Default::default()));
                            } else {
                                win.paint_quad(quad(Bounds { origin: point(px(bx - 4.0), px(by - 4.0)), size: size(px(8.0), px(8.0)) }, px(4.0), rgb(BG_WELL), px(1.5), rgba(0xEBEBF54D), Default::default()));
                            }
                        }
                    }).size_full())
                    .child(div().absolute().top(px(12.0)).bottom(px(12.0)).left(px(6.0)).w(px(24.0))
                        .child(div().absolute().top(relative(0.1)).mt(px(-5.5)).text_size(px(9.0)).text_color(rgba(0xEBEBF555)).child("+12"))
                        .child(div().absolute().top(relative(0.5)).mt(px(-5.5)).text_size(px(9.0)).text_color(rgba(0xEBEBF57A)).child("0"))
                        .child(div().absolute().bottom(relative(0.1)).mb(px(-5.5)).text_size(px(9.0)).text_color(rgba(0xEBEBF555)).child("-12"))))
                .child(div().w_full().px(px(13.0)).child(div().relative().w_full().h(px(14.0)).children(TICKS.into_iter().enumerate().map(|(idx, (hz, lbl, maj))| {
                    let el = div().absolute().top_0().text_size(px(9.5)).font_weight(FontWeight::MEDIUM).text_color(rgba(if maj { 0xEBEBF58F } else { TEXT_MUT })).child(lbl);
                    if idx == 0 { el.left_0() } else if idx == TICKS.len() - 1 { el.right_0() } else { el.left(relative(freq_to_log_t(hz))).ml(px(-14.0)).w(px(28.0)).text_center() }
                })))))
            .child(card().p(px(14.0)).gap(px(7.0))
                .child(div().flex().items_center().justify_between()
                    .child(div().flex().items_center().gap(px(8.0)).child(div().text_size(px(13.0)).font_weight(FontWeight::SEMIBOLD).child("7-Band Parametric EQ"))
                        .child(div().h(px(19.0)).px(px(7.0)).rounded_full().flex().items_center().whitespace_nowrap().text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD)
                            .bg(if custom_on { rgba(alpha_hex(SYS_CYAN, 0x22)) } else { rgb(BG_CONTROL) }).text_color(if custom_on { rgb(SYS_CYAN) } else { rgba(TEXT_MUT) }).child(format!("MODE {}", self.state.eq_mode))))
                    .child(div().flex().gap(px(8.0))
                        .child(self.pill("btn-cmode".into(), "Custom Mode (20)".into(), 24.0, if custom_on { Some(SYS_CYAN) } else { None }, |t| t.device.send(DeviceCommand::EnableCustomEq), cx))
                        .child(self.pill("btn-zero7".into(), "Zero Gains".into(), 24.0, None, |t| {
                            let mut any = false;
                            for i in 0..7 { if t.state.eq_bands[i].gain_db.abs() >= 0.05 { t.state.eq_bands[i].gain_db = 0.0; t.device.send(DeviceCommand::WriteBand(t.state.eq_bands[i])); any = true; } }
                            if any { t.refresh_curves(); }
                        }, cx))))
                .child(div().flex().items_center().gap(px(10.0)).px(px(12.0)).text_size(px(9.5)).font_weight(FontWeight::SEMIBOLD).text_color(rgba(TEXT_MUT))
                    .child(div().w(px(34.0)).child("ON")).child(div().w(px(72.0)).child("BAND")).child(div().w(px(84.0)).child("TYPE"))
                    .child(div().flex_1().pl(px(8.0)).child("FREQUENCY")).child(div().flex_1().pl(px(8.0)).child("GAIN")).child(div().w(px(150.0)).pl(px(8.0)).child("Q")))
                .children((0..7).map(|i| {
                    let (b, acc) = (self.state.eq_bands[i], if i <= 1 { SYS_AMBER } else { SYS_CYAN });
                    let has_gain = !matches!(b.filter_type, FilterType::HighPass | FilterType::LowPass);
                    let flbl = if b.freq_hz >= 1000 { format!("{:.1}k", b.freq_hz as f32 / 1000.0) } else { format!("{}Hz", b.freq_hz) };
                    div().h(px(36.0)).px(px(11.0)).rounded(px(9.0)).bg(rgb(BG_ROW)).border_1().border_color(rgba(HAIRLINE_ROW)).flex().items_center().gap(px(10.0))
                        .child(self.toggle(format!("eq-en-{i}").into(), b.enabled, acc, move |t| { t.state.eq_bands[i].enabled = !t.state.eq_bands[i].enabled; t.device.send(DeviceCommand::WriteBand(t.state.eq_bands[i])); t.refresh_curves(); }, cx))
                        .child(div().w(px(72.0)).flex_shrink_0().whitespace_nowrap().text_size(px(11.5)).font_weight(FontWeight::SEMIBOLD).text_color(if b.enabled { rgb(TEXT_PRI) } else { rgba(TEXT_MUT) }).child(EQ_LABELS[i]))
                        .child(div().id(SharedString::from(format!("eq-ty-{i}"))).w(px(84.0)).h(px(23.0)).flex_shrink_0().rounded(px(7.0)).bg(rgb(BG_CONTROL)).border_1().border_color(rgba(HAIRLINE))
                            .hover(|s| s.border_color(rgb(acc)).bg(rgb(BG_HOVER))).active(|s| s.opacity(0.82)).flex().items_center().justify_center().whitespace_nowrap().cursor_pointer()
                            .text_size(px(10.5)).font_weight(FontWeight::MEDIUM).text_color(if b.enabled { rgb(TEXT_PRI) } else { rgba(TEXT_MUT) })
                            .on_click(cx.listener(move |t, _, _, cx| { t.state.eq_bands[i].filter_type = t.state.eq_bands[i].filter_type.next(); t.device.send(DeviceCommand::WriteBand(t.state.eq_bands[i])); t.refresh_curves(); cx.notify(); }))
                            .child(b.filter_type.label()))
                        .child(div().flex_1().flex().items_center().gap(px(6.0)).child(self.slider(Slider::EqFreq(i), freq_to_log_t(b.freq_hz as f32), false, b.enabled, true, SYS_BLUE, true, cx)).child(self.value_pill(Slider::EqFreq(i), flbl, 50.0, SYS_BLUE, !b.enabled)))
                        .child(div().flex_1().flex().items_center().gap(px(6.0)).child(self.slider(Slider::EqGain(i), if has_gain { (b.gain_db + 12.0) / 24.0 } else { 0.5 }, true, b.enabled && has_gain, has_gain, acc, true, cx)).child(self.value_pill(Slider::EqGain(i), if has_gain { format!("{:+.1} dB", b.gain_db) } else { "—".into() }, 58.0, acc, !b.enabled || !has_gain || b.gain_db.abs() < 0.05)))
                        .child(div().w(px(150.0)).flex_shrink_0().flex().items_center().gap(px(6.0)).child(self.slider(Slider::EqQ(i), ((b.q - 0.1) / 9.9).clamp(0.0, 1.0), false, b.enabled, true, 0x94A3B8, true, cx)).child(self.value_pill(Slider::EqQ(i), format!("{:.1}", b.q), 38.0, 0x94A3B8, true)))
                }))).into_any_element()
    }
}

impl Render for Pd100xApp {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let body = match self.tab { Tab::General => self.general_tab(cx), Tab::Equalizer => self.equalizer_tab(cx) };
        div().id("root").size_full().flex().flex_col().bg(rgb(BG_ROOT)).text_color(rgb(TEXT_PRI))
            .on_mouse_move(cx.listener(|t, ev: &MouseMoveEvent, _, cx| {
                let Some(id) = t.drag else { return };
                if ev.pressed_button != Some(MouseButton::Left) { t.drag = None; cx.notify(); return; }
                if t.set_slider_x(id, ev.position.x) { cx.notify(); }
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|t, _, _, cx| { if t.drag.take().is_some() { cx.notify(); } }))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|t, _, _, cx| { if t.drag.take().is_some() { cx.notify(); } }))
            .child(self.top_bar(cx))
            .child(div().id("main-scroll").flex_1().overflow_y_scroll().px_5().py(px(14.0)).child(body))
            .child(div().h(px(32.0)).flex_shrink_0().flex().items_center().justify_between().gap(px(12.0)).px_5().bg(rgb(BG_HEADER)).border_t_1().border_color(rgba(HAIRLINE)).text_size(px(10.5))
                .child(div().min_w_0().overflow_hidden().flex().items_center().gap(px(7.0))
                    .child(div().size(px(6.0)).flex_shrink_0().rounded_full().bg(rgb(if self.error.is_some() { SYS_RED } else if self.connected { SYS_GREEN } else { SYS_AMBER })))
                    .child(div().whitespace_nowrap().text_color(if self.error.is_some() { rgb(SYS_RED) } else { rgba(TEXT_SEC) }).child(self.error.clone().unwrap_or_else(|| self.status.clone()))))
                .child(div().flex_shrink_0().flex().items_center().gap(px(10.0))
                    .when(!self.connected, |d| d.child(self.pill("btn-reconn".into(), "Reconnect".into(), 22.0, Some(SYS_CYAN), |t| t.device.send(DeviceCommand::Reconnect), cx)))
                    .child(div().whitespace_nowrap().text_color(rgba(TEXT_MUT)).child("Double-click any dB slider to reset to 0.0 dB"))))
    }
}
