//! Shared by the native solver and the interactive browser preview.
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcPoint {
    pub freq_hz: f64,
    pub mag_db: f64,
    pub phase_deg: f64,
    pub re: f64,
    pub im: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompensatorSpec {
    pub comp_type: String,
    pub f_ugf_hz: f64,
    pub f_z1_hz: Option<f64>,
    pub f_p1_hz: Option<f64>,
    pub f_z2_hz: Option<f64>,
    pub f_p2_hz: Option<f64>,
    pub r1_ohm: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct RcNetworkBom {
    pub comp_type: String,
    pub r1_ohm: f64,
    pub r2_ohm: Option<f64>,
    pub r3_ohm: Option<f64>,
    pub c1_f: f64,
    pub c2_f: Option<f64>,
    pub c3_f: Option<f64>,
    pub dc_integrator_ugf_hz: f64,
    pub midband_gain_db: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CompDesignResult {
    pub spec: CompensatorSpec,
    pub bom: RcNetworkBom,
    pub predicted_fc_hz: Option<f64>,
    pub predicted_phase_margin_deg: Option<f64>,
    pub predicted_gain_margin_db: Option<f64>,
    pub phase_boost_deg: f64,
    pub notes: Vec<String>,
}

pub fn norm_comp_type(s: &str) -> &'static str {
    match s.trim().to_ascii_lowercase().as_str() {
        "type1" | "1" | "i" | "type_1" | "type-1" => "type1",
        "type2" | "2" | "ii" | "type_2" | "type-2" => "type2",
        _ => "type3",
    }
}

/// Evaluate exact continuous-time compensator transfer function Hc(j*2*pi*f) -> (re, im, mag_db, phase_deg).
pub fn eval_compensator_freq(spec: &CompensatorSpec, freq_hz: f64) -> (f64, f64, f64, f64) {
    let f = freq_hz.max(1e-6);
    // Integrator: f_ugf / (j * f) = -j * (f_ugf / f)
    let mut re = 0.0_f64;
    let mut im = -spec.f_ugf_hz / f;

    let mul_lead_lag = |re: f64, im: f64, fz: f64, fp: f64| -> (f64, f64) {
        // (1 + j*f/fz) / (1 + j*f/fp)
        let nr = 1.0;
        let ni = f / fz.max(1e-6);
        let dr = 1.0;
        let di = f / fp.max(1e-6);
        let d2 = dr * dr + di * di;
        let rr = (nr * dr + ni * di) / d2;
        let ri = (ni * dr - nr * di) / d2;
        (re * rr - im * ri, re * ri + im * rr)
    };

    let ct = norm_comp_type(&spec.comp_type);
    if ct == "type2" || ct == "type3" {
        if let (Some(fz1), Some(fp1)) = (spec.f_z1_hz, spec.f_p1_hz) {
            if fz1 > 0.0 && fp1 > 0.0 {
                let (nr, ni) = mul_lead_lag(re, im, fz1, fp1);
                re = nr;
                im = ni;
            }
        }
    }
    if ct == "type3" {
        if let (Some(fz2), Some(fp2)) = (spec.f_z2_hz, spec.f_p2_hz) {
            if fz2 > 0.0 && fp2 > 0.0 {
                let (nr, ni) = mul_lead_lag(re, im, fz2, fp2);
                re = nr;
                im = ni;
            }
        }
    }

    let mag = (re * re + im * im).sqrt().max(1e-30);
    let mag_db = 20.0 * mag.log10();
    let mut phase_deg = -90.0;
    if ct == "type2" || ct == "type3" {
        if let (Some(fz1), Some(fp1)) = (spec.f_z1_hz, spec.f_p1_hz) {
            if fz1 > 0.0 && fp1 > 0.0 {
                phase_deg += (f / fz1).atan().to_degrees() - (f / fp1).atan().to_degrees();
            }
        }
    }
    if ct == "type3" {
        if let (Some(fz2), Some(fp2)) = (spec.f_z2_hz, spec.f_p2_hz) {
            if fz2 > 0.0 && fp2 > 0.0 {
                phase_deg += (f / fz2).atan().to_degrees() - (f / fp2).atan().to_degrees();
            }
        }
    }
    (re, im, mag_db, phase_deg)
}

/// Exact op-amp RC network BOM for Type I / II / III compensator given R1.
pub fn synthesize_rc_bom(spec: &CompensatorSpec) -> RcNetworkBom {
    let ct = norm_comp_type(&spec.comp_type).to_string();
    let r1 = spec.r1_ohm.max(100.0);
    let f_ugf = spec.f_ugf_hz.max(1.0);
    let c_tot = 1.0 / (2.0 * PI * f_ugf * r1);

    if ct == "type1" {
        return RcNetworkBom {
            comp_type: ct,
            r1_ohm: r1,
            r2_ohm: None,
            r3_ohm: None,
            c1_f: c_tot,
            c2_f: None,
            c3_f: None,
            dc_integrator_ugf_hz: f_ugf,
            midband_gain_db: 0.0,
        };
    }

    let fz1 = spec.f_z1_hz.unwrap_or(f_ugf * 0.5).max(1.0);
    let fp1 = spec.f_p1_hz.unwrap_or(fz1 * 10.0).max(fz1 * 1.05);
    let c2 = c_tot * (fz1 / fp1);
    let c1 = (c_tot - c2).max(1e-15);
    let r2 = 1.0 / (2.0 * PI * fz1 * c1);
    let midband_gain_db = 20.0 * (r2 / r1).max(1e-12).log10();

    if ct == "type2" {
        return RcNetworkBom {
            comp_type: ct,
            r1_ohm: r1,
            r2_ohm: Some(r2),
            r3_ohm: None,
            c1_f: c1,
            c2_f: Some(c2),
            c3_f: None,
            dc_integrator_ugf_hz: f_ugf,
            midband_gain_db,
        };
    }

    let fz2 = spec.f_z2_hz.unwrap_or(fz1).max(1.0);
    let fp2 = spec.f_p2_hz.unwrap_or(fp1).max(fz2 * 1.05);
    let ratio = (fp2 / fz2 - 1.0).max(0.05);
    let r3 = r1 / ratio;
    let c3 = 1.0 / (2.0 * PI * fp2 * r3);

    RcNetworkBom {
        comp_type: ct,
        r1_ohm: r1,
        r2_ohm: Some(r2),
        r3_ohm: Some(r3),
        c1_f: c1,
        c2_f: Some(c2),
        c3_f: Some(c3),
        dc_integrator_ugf_hz: f_ugf,
        midband_gain_db,
    }
}

fn interp_bode(pts: &[AcPoint], freq_hz: f64) -> Option<(f64, f64)> {
    if pts.is_empty() {
        return None;
    }
    if freq_hz <= pts[0].freq_hz {
        return Some((pts[0].mag_db, pts[0].phase_deg));
    }
    let last = pts.last().unwrap();
    if freq_hz >= last.freq_hz {
        return Some((last.mag_db, last.phase_deg));
    }
    let lf = freq_hz.ln();
    for w in pts.windows(2) {
        if freq_hz >= w[0].freq_hz && freq_hz <= w[1].freq_hz {
            let l0 = w[0].freq_hz.ln();
            let l1 = w[1].freq_hz.ln();
            let t = if (l1 - l0).abs() > 1e-12 {
                (lf - l0) / (l1 - l0)
            } else {
                0.0
            };
            let mag = w[0].mag_db + t * (w[1].mag_db - w[0].mag_db);
            let ph = w[0].phase_deg + t * (w[1].phase_deg - w[0].phase_deg);
            return Some((mag, ph));
        }
    }
    None
}

/// Evaluate predicted open-loop margins when cascading `spec` with `plant_pts`.
pub fn predict_loop_margins(
    spec: &CompensatorSpec,
    plant_pts: &[AcPoint],
) -> (Option<f64>, Option<f64>, Option<f64>) {
    let points: Vec<_> = plant_pts
        .iter()
        .map(|p| {
            let (_, _, mag, phase) = eval_compensator_freq(spec, p.freq_hz);
            AcPoint {
                mag_db: p.mag_db + mag,
                phase_deg: p.phase_deg + phase,
                ..p.clone()
            }
        })
        .collect();
    let (fc, pm, gm, _) = margins(&points, f64::INFINITY);
    (fc, pm, gm)
}

fn interp_log_f(f0: f64, f1: f64, y0: f64, y1: f64, y: f64) -> f64 {
    let t = (y - y0) / (y1 - y0);
    let lf = f0.ln() + t * (f1.ln() - f0.ln());
    lf.exp()
}

pub fn margins(pts: &[AcPoint], nyq_limit: f64) -> (Option<f64>, Option<f64>, Option<f64>, usize) {
    let mut fc = None;
    let mut pm: Option<f64> = None;
    let mut crossings = 0usize;
    for i in 0..pts.len().saturating_sub(1) {
        let (p0, p1) = (&pts[i], &pts[i + 1]);
        if p0.freq_hz > nyq_limit {
            break;
        }
        if p0.mag_db >= 0.0 && p1.mag_db < 0.0 {
            let f = interp_log_f(p0.freq_hz, p1.freq_hz, p0.mag_db, p1.mag_db, 0.0);
            if f > nyq_limit {
                continue;
            }
            crossings += 1;
            let t = -p0.mag_db / (p1.mag_db - p0.mag_db);
            let ph = p0.phase_deg + t * (p1.phase_deg - p0.phase_deg);
            // Remove positive wraps only. Unwrapped lag beyond -360 degrees
            // on an inverting plant must never turn into a positive margin.
            let cand_pm = if ph > 0.0 {
                ph.rem_euclid(360.0) - 180.0
            } else {
                180.0 + ph
            };
            if pm.map_or(true, |cur| cand_pm < cur) {
                fc = Some(f);
                pm = Some(cand_pm);
            }
        }
    }
    let mut gm: Option<f64> = None;
    for i in 0..pts.len().saturating_sub(1) {
        let (p0, p1) = (&pts[i], &pts[i + 1]);
        if p0.freq_hz > nyq_limit {
            break;
        }
        if p0.phase_deg >= -180.0 && p1.phase_deg < -180.0 {
            let t = (-180.0 - p0.phase_deg) / (p1.phase_deg - p0.phase_deg);
            let f = interp_log_f(p0.freq_hz, p1.freq_hz, p0.phase_deg, p1.phase_deg, -180.0);
            if f > nyq_limit {
                continue;
            }
            let m = p0.mag_db + t * (p1.mag_db - p0.mag_db);
            let cand_gm = -m;
            if gm.map_or(true, |cur| cand_gm < cur) {
                gm = Some(cand_gm);
            }
        }
    }
    (fc, pm, gm, crossings)
}

/// Venable K-factor automated Type I/II/III compensator synthesis from plant Bode curve.
pub fn design_k_factor(
    comp_type: &str,
    plant_pts: &[AcPoint],
    target_fc_hz: f64,
    target_pm_deg: f64,
    r1_ohm: f64,
) -> CompDesignResult {
    let ct = norm_comp_type(comp_type);
    let fc = target_fc_hz.max(10.0);
    let pm_target = target_pm_deg.clamp(20.0, 85.0);
    let (plant_mag_db, plant_phase_deg) = interp_bode(plant_pts, fc).unwrap_or((0.0, -140.0));
    let mut notes = Vec::new();

    // Required phase boost: PM_target = 180 + plant_phase - 90 + boost => boost = PM_target - 90 - plant_phase
    let raw_boost = pm_target - 90.0 - plant_phase_deg;

    let (fz1, fp1, fz2, fp2, actual_boost) = match ct {
        "type1" => {
            if raw_boost > 5.0 {
                notes.push(format!(
                    "Type I 无法提供相位提升（需 {:.1}°），建议改用 Type II 或 Type III",
                    raw_boost
                ));
            }
            (None, None, None, None, 0.0)
        }
        "type2" => {
            let boost = raw_boost.clamp(5.0, 82.0);
            if raw_boost > 82.0 {
                notes.push(format!(
                    "目标相位提升 {:.1}° 超出 Type II 极限 (~82°)，已钳位，建议改用 Type III",
                    raw_boost
                ));
            }
            let k = ((45.0 + boost * 0.5).to_radians()).tan().max(1.1);
            (Some(fc / k), Some(fc * k), None, None, boost)
        }
        _ => {
            let boost = raw_boost.clamp(10.0, 155.0);
            let sqrt_k = ((45.0 + boost * 0.25).to_radians()).tan().max(1.1);
            let fz = fc / sqrt_k;
            let fp = fc * sqrt_k;
            (Some(fz), Some(fp), Some(fz), Some(fp), boost)
        }
    };

    // Scale f_ugf so |Hc(fc)| * |Gp(fc)| = 1 (0 dB crossover at fc)
    let unit_spec = CompensatorSpec {
        comp_type: ct.to_string(),
        f_ugf_hz: 1.0,
        f_z1_hz: fz1,
        f_p1_hz: fp1,
        f_z2_hz: fz2,
        f_p2_hz: fp2,
        r1_ohm: r1_ohm.max(100.0),
    };
    let (_, _, unit_mag_db, _) = eval_compensator_freq(&unit_spec, fc);
    let needed_mag_db = -plant_mag_db;
    let f_ugf = 10.0_f64
        .powf((needed_mag_db - unit_mag_db) / 20.0)
        .clamp(1.0, 1e8);

    let spec = CompensatorSpec {
        comp_type: ct.to_string(),
        f_ugf_hz: f_ugf,
        f_z1_hz: fz1,
        f_p1_hz: fp1,
        f_z2_hz: fz2,
        f_p2_hz: fp2,
        r1_ohm: r1_ohm.max(100.0),
    };
    let bom = synthesize_rc_bom(&spec);
    let (p_fc, p_pm, p_gm) = predict_loop_margins(&spec, plant_pts);
    CompDesignResult {
        spec,
        bom,
        predicted_fc_hz: p_fc,
        predicted_phase_margin_deg: p_pm,
        predicted_gain_margin_db: p_gm,
        phase_boost_deg: actual_boost,
        notes,
    }
}

pub fn recover(mut points: Vec<AcPoint>, existing: Option<&CompensatorSpec>) -> Vec<AcPoint> {
    let mut shift = None;
    for p in &mut points {
        if let Some(spec) = existing {
            let (_, _, mag, phase) = eval_compensator_freq(spec, p.freq_hz);
            p.mag_db -= mag;
            p.phase_deg -= phase;
            let amplitude = 10f64.powf(p.mag_db / 20.0);
            let (sin, cos) = p.phase_deg.to_radians().sin_cos();
            p.re = amplitude * cos;
            p.im = amplitude * sin;
        }
        let offset = shift.get_or_insert_with(|| {
            let phase = p.phase_deg % 360.0;
            let wrapped = if phase > 180. {
                phase - 360.
            } else if phase < -180. {
                phase + 360.
            } else {
                phase
            };
            wrapped - p.phase_deg
        });
        p.phase_deg += *offset;
    }
    points
}
