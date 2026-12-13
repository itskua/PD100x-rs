use crate::protocol::{EqBand, FilterType};
use std::f64::consts::PI;
use std::sync::OnceLock;

const SR: f64 = 48_000.0;
pub const CURVE_POINTS: usize = 128;

struct FreqGrid {
    t: [f32; CURVE_POINTS],
    cos_w: [f64; CURVE_POINTS], sin_w: [f64; CURVE_POINTS],
    cos_2w: [f64; CURVE_POINTS], sin_2w: [f64; CURVE_POINTS],
}

fn grid() -> &'static FreqGrid {
    static GRID: OnceLock<FreqGrid> = OnceLock::new();
    GRID.get_or_init(|| {
        let (lmin, lmax) = (20.0_f64.ln(), 20_000.0_f64.ln());
        let mut g = FreqGrid {
            t: [0.0; CURVE_POINTS], cos_w: [0.0; CURVE_POINTS], sin_w: [0.0; CURVE_POINTS],
            cos_2w: [0.0; CURVE_POINTS], sin_2w: [0.0; CURVE_POINTS],
        };
        for i in 0..CURVE_POINTS {
            let t = i as f64 / (CURVE_POINTS - 1) as f64;
            let w = 2.0 * PI * (lmin + t * (lmax - lmin)).exp() / SR;
            g.t[i] = t as f32;
            (g.sin_w[i], g.cos_w[i]) = w.sin_cos();
            (g.sin_2w[i], g.cos_2w[i]) = (2.0 * w).sin_cos();
        }
        g
    })
}

/// Evaluates combined biquad magnitude on the stack with zero heap allocations.
pub fn compute_response_curve(bands: &[EqBand]) -> [(f32, f32); CURVE_POINTS] {
    let g = grid();
    let mut coeffs = [[0.0_f64; 6]; 10];
    let mut n = 0;
    for b in bands {
        if let Some(c) = biquad_coeffs(b) { coeffs[n] = c; n += 1; if n == 10 { break; } }
    }
    let active = &coeffs[..n];
    let mut out = [(0.0_f32, 0.0_f32); CURVE_POINTS];
    for i in 0..CURVE_POINTS {
        let (cw, sw, c2w, s2w) = (g.cos_w[i], g.sin_w[i], g.cos_2w[i], g.sin_2w[i]);
        let mut gain2 = 1.0_f64;
        for &[b0, b1, b2, a0, a1, a2] in active {
            let (nr, ni) = (b0 + b1 * cw + b2 * c2w, b1 * sw + b2 * s2w);
            let (dr, di) = (a0 + a1 * cw + a2 * c2w, a1 * sw + a2 * s2w);
            gain2 *= (nr * nr + ni * ni) / (dr * dr + di * di).max(1e-24);
        }
        out[i] = (g.t[i], (10.0 * gain2.max(1e-12).log10()).clamp(-24.0, 24.0) as f32);
    }
    out
}

fn biquad_coeffs(b: &EqBand) -> Option<[f64; 6]> {
    if !b.enabled { return None; }
    let (sw, cw) = (2.0 * PI * (b.freq_hz as f64).clamp(20.0, SR * 0.45) / SR).sin_cos();
    let alpha = sw / (2.0 * (b.q as f64).clamp(0.1, 20.0));
    let a = 10.0_f64.powf((b.gain_db as f64).clamp(-24.0, 24.0) / 40.0);
    let s = 2.0 * a.sqrt() * alpha;
    Some(match b.filter_type {
        FilterType::Peak => [1.0 + alpha * a, -2.0 * cw, 1.0 - alpha * a, 1.0 + alpha / a, -2.0 * cw, 1.0 - alpha / a],
        FilterType::LowPass => [(1.0 - cw) * 0.5, 1.0 - cw, (1.0 - cw) * 0.5, 1.0 + alpha, -2.0 * cw, 1.0 - alpha],
        FilterType::HighPass => [(1.0 + cw) * 0.5, -(1.0 + cw), (1.0 + cw) * 0.5, 1.0 + alpha, -2.0 * cw, 1.0 - alpha],
        FilterType::LowShelf => [a * ((a + 1.0) - (a - 1.0) * cw + s), 2.0 * a * ((a - 1.0) - (a + 1.0) * cw), a * ((a + 1.0) - (a - 1.0) * cw - s), (a + 1.0) + (a - 1.0) * cw + s, -2.0 * ((a - 1.0) + (a + 1.0) * cw), (a + 1.0) + (a - 1.0) * cw - s],
        FilterType::HighShelf => [a * ((a + 1.0) + (a - 1.0) * cw + s), -2.0 * a * ((a - 1.0) + (a + 1.0) * cw), a * ((a + 1.0) + (a - 1.0) * cw - s), (a + 1.0) - (a - 1.0) * cw + s, 2.0 * ((a - 1.0) - (a + 1.0) * cw), (a + 1.0) - (a - 1.0) * cw - s],
    })
}

pub fn freq_to_log_t(f: f32) -> f32 {
    ((f.clamp(20.0, 20_000.0).ln() - 20.0_f32.ln()) / (20_000.0_f32.ln() - 20.0_f32.ln())).clamp(0.0, 1.0)
}

pub fn log_t_to_freq(t: f32) -> u16 {
    (20.0_f32.ln() + t.clamp(0.0, 1.0) * (20_000.0_f32.ln() - 20.0_f32.ln())).exp().round().clamp(20.0, 20_000.0) as u16
}
