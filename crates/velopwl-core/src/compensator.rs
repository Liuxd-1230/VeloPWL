//! M9: Type I/II/III compensator synthesis & RC BOM, FFT spectrum, waveform measurement,
//! and parallel parameter design optimizer.

use crate::ac::{sweep_control_to_output, sweep_loop_gain, AcOptions, AcPoint};
use crate::netlist::{Device, Netlist, SwitchControlSpec};
use crate::pop::{solve_pop_with, PopOptions};
use crate::stability::analyze_stability;
use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::f64::consts::PI;
use std::time::Instant;
use velopwl_ir::{CircuitIR, Element, NumExpr};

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

fn norm_comp_type(s: &str) -> &'static str {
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
    if plant_pts.len() < 2 {
        return (None, None, None);
    }
    let mut freqs = Vec::with_capacity(plant_pts.len());
    let mut mags = Vec::with_capacity(plant_pts.len());
    let mut phases = Vec::with_capacity(plant_pts.len());
    for p in plant_pts {
        let (_, _, cmag, cph) = eval_compensator_freq(spec, p.freq_hz);
        freqs.push(p.freq_hz);
        mags.push(p.mag_db + cmag);
        phases.push(p.phase_deg + cph);
    }
    let mut fc = None;
    let mut pm: Option<f64> = None;
    for i in 0..freqs.len() - 1 {
        if mags[i] >= 0.0 && mags[i + 1] < 0.0 {
            let t = -mags[i] / (mags[i + 1] - mags[i]);
            let f = (freqs[i].ln() + t * (freqs[i + 1].ln() - freqs[i].ln())).exp();
            let ph = phases[i] + t * (phases[i + 1] - phases[i]);
            let cand_pm = 180.0 + ph;
            if pm.map_or(true, |cur| cand_pm < cur) {
                fc = Some(f);
                pm = Some(cand_pm);
            }
        }
    }
    let mut gm: Option<f64> = None;
    for i in 0..freqs.len() - 1 {
        if phases[i] >= -180.0 && phases[i + 1] < -180.0 {
            let t = (-180.0 - phases[i]) / (phases[i + 1] - phases[i]);
            let m = mags[i] + t * (mags[i + 1] - mags[i]);
            let cand_gm = -m;
            if gm.map_or(true, |cur| cand_gm < cur) {
                gm = Some(cand_gm);
            }
        }
    }
    (fc, pm, gm)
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
    let f_ugf = 10.0_f64.powf((needed_mag_db - unit_mag_db) / 20.0).clamp(1.0, 1e8);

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

/// Extract plant Bode points (G_vd or uncompensated plant) from a circuit IR for compensator design.
pub fn extract_plant_bode(ir: &CircuitIR, f_start: f64, f_stop: f64) -> Result<(Vec<AcPoint>, f64), String> {
    let net = Netlist::from_ir(ir)?;
    let fsw = net.switching_period().map(|p| 1.0 / p).unwrap_or(100e3);
    let pop = solve_pop_with(&net, &PopOptions::default());
    if !pop.converged {
        return Err("POP did not converge for plant extraction".into());
    }
    let opt = AcOptions {
        f_start: f_start.max(10.0),
        f_stop: f_stop.min(fsw * 0.45).max(f_start * 10.0),
        points_per_decade: 40,
        ..Default::default()
    };

    // Check if circuit has a Compensator + VREF -> extract T(jw) and divide out existing Hc(jw) to recover plant!
    let existing_comp = ir.elements.iter().find_map(|e| match e {
        Element::Compensator {
            comp_type,
            f_ugf,
            f_z1,
            f_p1,
            f_z2,
            f_p2,
            r1_ref,
            ..
        } => {
            let ev = |ex: &NumExpr| crate::netlist::eval(ex, &ir.parameters).ok();
            Some(CompensatorSpec {
                comp_type: comp_type.clone(),
                f_ugf_hz: ev(f_ugf)?,
                f_z1_hz: f_z1.as_ref().and_then(ev),
                f_p1_hz: f_p1.as_ref().and_then(ev),
                f_z2_hz: f_z2.as_ref().and_then(ev),
                f_p2_hz: f_p2.as_ref().and_then(ev),
                r1_ohm: *r1_ref,
            })
        }
        _ => None,
    });

    let has_clock_switch = net.devices.iter().any(|d| {
        matches!(
            d,
            Device::PwlSwitch {
                control: SwitchControlSpec::Clock(_),
                ..
            }
        )
    });
    if has_clock_switch {
        let ac = sweep_control_to_output(&net, &pop, &opt);
        if !ac.converged || ac.points.is_empty() {
            return Err("open-loop control-to-output AC failed".into());
        }
        return Ok((ac.points, fsw));
    }

    let vref_id = net
        .devices
        .iter()
        .find_map(|d| match d {
            Device::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => Some(id.clone()),
            _ => None,
        })
        .ok_or_else(|| "no clock switch or VREF source found for AC extraction".to_string())?;

    let loop_ac = sweep_loop_gain(&net, &pop, &vref_id, &opt);
    if !loop_ac.converged || loop_ac.points.is_empty() {
        return Err("closed-loop AC sweep failed".into());
    }
    if let Some(comp) = existing_comp {
        // Recover G_plant(jw) = T(jw) / H_c_old(jw), and normalize DC phase to (-180, 180]
        let mut pts: Vec<AcPoint> = loop_ac
            .points
            .iter()
            .map(|p| {
                let (_, _, cmag, cph) = eval_compensator_freq(&comp, p.freq_hz);
                let mag_db = p.mag_db - cmag;
                let phase_deg = p.phase_deg - cph;
                let lin = 10.0_f64.powf(mag_db / 20.0);
                let rad = phase_deg.to_radians();
                AcPoint {
                    freq_hz: p.freq_hz,
                    mag_db,
                    phase_deg,
                    re: lin * rad.cos(),
                    im: lin * rad.sin(),
                }
            })
            .collect();
        if let Some(first) = pts.first() {
            let mut shift = 0.0_f64;
            let mut ph0 = first.phase_deg;
            while ph0 > 180.0 {
                ph0 -= 360.0;
                shift -= 360.0;
            }
            while ph0 < -180.0 {
                ph0 += 360.0;
                shift += 360.0;
            }
            if shift.abs() > 1.0 {
                for p in &mut pts {
                    p.phase_deg += shift;
                }
            }
        }
        Ok((pts, fsw))
    } else {
        Ok((loop_ac.points, fsw))
    }
}

/// Closed-loop verified compensator synthesis: starts from K-Factor analytical synthesis
/// and runs up to 4 fast damped closed-loop Floquet AC iterations to absorb PWM ripple-slope
/// modulator gain shifts & discrete-step phase effects so actual closed-loop fc & PM hit targets.
pub fn design_compensator_closed_loop(
    ir: &CircuitIR,
    comp_type: &str,
    target_fc_hz: f64,
    target_pm_deg: f64,
    r1_ohm: f64,
) -> CompDesignResult {
    let ct = norm_comp_type(comp_type);
    let (plant_pts, fsw) = extract_plant_bode(ir, 10.0, 500_000.0)
        .unwrap_or_else(|_| (Vec::new(), 100_000.0));
    let fc_tgt = target_fc_hz.clamp(20.0, (fsw * 0.35).max(200.0));
    let pm_tgt = target_pm_deg.clamp(20.0, 82.0);
    let mut best = design_k_factor(ct, &plant_pts, fc_tgt, pm_tgt, r1_ohm);

    // If the circuit contains a Compensator + VREF, refine against true closed-loop Floquet AC
    let has_comp = ir.elements.iter().any(|e| matches!(e, Element::Compensator { .. }));
    let vref_id = ir.elements.iter().find_map(|e| match e {
        Element::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => Some(id.clone()),
        _ => None,
    });
    if !has_comp || vref_id.is_none() {
        return best;
    }
    let vref = vref_id.unwrap();

    let eval_closed = |spec: &CompensatorSpec| -> Option<(f64, f64, Option<f64>)> {
        let mut test_ir = ir.clone();
        apply_compensator_to_ir(&mut test_ir, spec, None).ok()?;
        let net = Netlist::from_ir(&test_ir).ok()?;
        let pop = solve_pop_with(&net, &PopOptions::default());
        if !pop.converged {
            return None;
        }
        let ac_opt = AcOptions {
            f_start: (fc_tgt * 0.05).clamp(10.0, 500.0),
            f_stop: (fsw * 0.45).max(fc_tgt * 3.0),
            points_per_decade: 28,
            ..Default::default()
        };
        let ac = sweep_loop_gain(&net, &pop, &vref, &ac_opt);
        if !ac.converged {
            return None;
        }
        let fc = ac.fc_hz?;
        let pm = ac.phase_margin_deg?;
        Some((fc, pm, ac.gain_margin_db))
    };

    let mut cur_spec = best.spec.clone();
    let mut cur_boost = best.phase_boost_deg;
    let mut best_err = f64::INFINITY;
    let mut best_verified: Option<(CompensatorSpec, f64, f64, Option<f64>, f64)> = None;

    for _iter in 0..5 {
        let Some((fc_act, pm_act, gm_act)) = eval_closed(&cur_spec) else {
            break;
        };
        let fc_rel_err = (fc_act - fc_tgt).abs() / fc_tgt;
        let pm_err = (pm_act - pm_tgt).abs();
        let score = fc_rel_err * 40.0 + pm_err;
        if score < best_err {
            best_err = score;
            best_verified = Some((cur_spec.clone(), fc_act, pm_act, gm_act, cur_boost));
        }
        if fc_rel_err < 0.015 && (ct == "type1" || pm_err < 0.7) {
            break;
        }

        // Update boost for Type II / Type III
        let (fz1, fp1, fz2, fp2) = match ct {
            "type1" => (None, None, None, None),
            "type2" => {
                cur_boost = (cur_boost + 0.85 * (pm_tgt - pm_act)).clamp(5.0, 82.0);
                let k = ((45.0 + cur_boost * 0.5).to_radians()).tan().max(1.1);
                (Some(fc_tgt / k), Some(fc_tgt * k), None, None)
            }
            _ => {
                cur_boost = (cur_boost + 0.85 * (pm_tgt - pm_act)).clamp(10.0, 158.0);
                let sqrt_k = ((45.0 + cur_boost * 0.25).to_radians()).tan().max(1.1);
                let fz = fc_tgt / sqrt_k;
                let fp = fc_tgt * sqrt_k;
                (Some(fz), Some(fp), Some(fz), Some(fp))
            }
        };

        // Keep |Hc(fc_tgt)| scaled proportionally to hit target_fc_hz
        let old_mag = eval_compensator_freq(&cur_spec, fc_tgt).2;
        let next_unit = CompensatorSpec {
            comp_type: ct.to_string(),
            f_ugf_hz: 1.0,
            f_z1_hz: fz1,
            f_p1_hz: fp1,
            f_z2_hz: fz2,
            f_p2_hz: fp2,
            r1_ohm: cur_spec.r1_ohm,
        };
        let next_unit_mag = eval_compensator_freq(&next_unit, fc_tgt).2;
        // Scale crossover gain using actual vs target crossover ratio (~ -20 dB/dec slope near fc)
        let gain_corr_db = 20.0 * (fc_tgt / fc_act.max(1.0)).log10() * 0.9;
        let target_comp_mag = old_mag + gain_corr_db;
        let next_fugf = 10.0_f64
            .powf((target_comp_mag - next_unit_mag) / 20.0)
            .clamp(1.0, 1e8);

        cur_spec = CompensatorSpec {
            comp_type: ct.to_string(),
            f_ugf_hz: next_fugf,
            f_z1_hz: fz1,
            f_p1_hz: fp1,
            f_z2_hz: fz2,
            f_p2_hz: fp2,
            r1_ohm: cur_spec.r1_ohm,
        };
    }

    if let Some((spec, fc_act, pm_act, gm_act, boost)) = best_verified {
        best.spec = spec.clone();
        best.bom = synthesize_rc_bom(&spec);
        best.predicted_fc_hz = Some(fc_act);
        best.predicted_phase_margin_deg = Some(pm_act);
        best.predicted_gain_margin_db = gm_act;
        best.phase_boost_deg = boost;
        if ct == "type2" && (pm_act - pm_tgt).abs() > 5.0 {
            best.notes.push(format!(
                "Type II 相位提升已达物理极限（实测 PM={:.1}° < 目标 {:.1}°），建议切换 Type III",
                pm_act, pm_tgt
            ));
        }
    }
    best
}

// ============================================================================
// Radix-2 FFT Spectrum Analysis (Parity with Web FFT)
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FftPeak {
    pub freq_hz: f64,
    pub mag_abs: f64,
    pub mag_db: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FftAnalysisResult {
    pub n_bins: usize,
    pub fs_hz: f64,
    pub df_hz: f64,
    pub dc_value: f64,
    pub fundamental_hz: f64,
    pub fundamental_mag: f64,
    pub fundamental_db: f64,
    pub thd_pct: f64,
    pub subharmonic_dbc: Option<f64>,
    pub subharmonic_flag: bool,
    pub top_peaks: Vec<FftPeak>,
}

pub fn compute_fft(t: &[f64], y: &[f64], requested_n: usize) -> Option<FftAnalysisResult> {
    if t.len() < 8 || t.len() != y.len() {
        return None;
    }
    let t0 = t[0];
    let t1 = *t.last()?;
    let span = t1 - t0;
    if !(span > 0.0) {
        return None;
    }
    let mut n = 64usize;
    let cap = requested_n.clamp(64, 4096);
    while n * 2 <= cap {
        n *= 2;
    }
    let dt = span / (n as f64);
    let fs_hz = 1.0 / dt;

    // Linearly resample onto uniform grid
    let mut re = vec![0.0_f64; n];
    let mut im = vec![0.0_f64; n];
    let mut idx = 0usize;
    for k in 0..n {
        let tk = t0 + (k as f64) * dt;
        while idx + 2 < t.len() && t[idx + 1] < tk {
            idx += 1;
        }
        let ta = t[idx];
        let tb = t[idx + 1];
        let frac = if (tb - ta).abs() > 1e-30 {
            ((tk - ta) / (tb - ta)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        re[k] = y[idx] + frac * (y[idx + 1] - y[idx]);
    }
    let dc_value = re.iter().sum::<f64>() / (n as f64);
    // Subtract DC & apply Hann window (coherent gain = 0.5)
    for k in 0..n {
        let w = 0.5 * (1.0 - (2.0 * PI * (k as f64) / (n as f64)).cos());
        re[k] = (re[k] - dc_value) * w;
    }

    // In-place Cooley-Tukey Radix-2 FFT
    let mut j = 0usize;
    for i in 1..n {
        let mut bit = n >> 1;
        while (j & bit) != 0 {
            j ^= bit;
            bit >>= 1;
        }
        j ^= bit;
        if i < j {
            re.swap(i, j);
            im.swap(i, j);
        }
    }
    let mut len = 2usize;
    while len <= n {
        let ang = -2.0 * PI / (len as f64);
        let wlen_r = ang.cos();
        let wlen_i = ang.sin();
        let mut i = 0usize;
        while i < n {
            let mut wr = 1.0;
            let mut wi = 0.0;
            for k in 0..(len / 2) {
                let u_r = re[i + k];
                let u_i = im[i + k];
                let v_r = re[i + k + len / 2] * wr - im[i + k + len / 2] * wi;
                let v_i = re[i + k + len / 2] * wi + im[i + k + len / 2] * wr;
                re[i + k] = u_r + v_r;
                im[i + k] = u_i + v_i;
                re[i + k + len / 2] = u_r - v_r;
                im[i + k + len / 2] = u_i - v_i;
                let nwr = wr * wlen_r - wi * wlen_i;
                wi = wr * wlen_i + wi * wlen_r;
                wr = nwr;
            }
            i += len;
        }
        len <<= 1;
    }

    let half = n / 2;
    let df_hz = fs_hz / (n as f64);
    let scale = 4.0 / (n as f64); // 2x one-sided * 2x Hann coherent gain compensation
    let mut mags = vec![0.0_f64; half];
    for k in 1..half {
        mags[k] = (re[k] * re[k] + im[k] * im[k]).sqrt() * scale;
    }

    let mut peak_bin = 1usize;
    for k in 2..half {
        if mags[k] > mags[peak_bin] {
            peak_bin = k;
        }
    }
    let fundamental_hz = (peak_bin as f64) * df_hz;
    let fundamental_mag = mags[peak_bin];
    let fundamental_db = 20.0 * fundamental_mag.max(1e-12).log10();

    // THD over harmonics 2..=10
    let mut harm_sq = 0.0_f64;
    for h in 2..=10 {
        let b = peak_bin * h;
        if b < half {
            let mut local = mags[b];
            if b > 1 {
                local = local.max(mags[b - 1]);
            }
            if b + 1 < half {
                local = local.max(mags[b + 1]);
            }
            harm_sq += local * local;
        }
    }
    let thd_pct = if fundamental_mag > 1e-12 {
        (harm_sq.sqrt() / fundamental_mag) * 100.0
    } else {
        0.0
    };

    // Subharmonic f1/2 spur check (exclude Hann main lobe around peak_bin: hi <= peak_bin - 2)
    let mut subharmonic_dbc = None;
    if peak_bin >= 4 && fundamental_mag > 1e-12 {
        let half_bin = peak_bin / 2;
        let lo = half_bin.saturating_sub(1).max(1);
        let hi = (peak_bin.saturating_sub(2)).min(half_bin + 1);
        if lo <= hi {
            let mut smax = 0.0_f64;
            for b in lo..=hi {
                smax = smax.max(mags[b]);
            }
            subharmonic_dbc = Some(20.0 * (smax.max(1e-12) / fundamental_mag).log10());
        }
    }
    let subharmonic_flag = subharmonic_dbc.map_or(false, |d| d > -20.0);

    // Top 8 local spectral peaks
    let mut peaks: Vec<FftPeak> = Vec::new();
    for k in 1..(half - 1) {
        if mags[k] >= mags[k - 1] && mags[k] >= mags[k + 1] && mags[k] > 1e-12 {
            peaks.push(FftPeak {
                freq_hz: (k as f64) * df_hz,
                mag_abs: mags[k],
                mag_db: 20.0 * mags[k].log10(),
            });
        }
    }
    peaks.sort_by(|a, b| b.mag_abs.partial_cmp(&a.mag_abs).unwrap_or(std::cmp::Ordering::Equal));
    peaks.truncate(8);

    Some(FftAnalysisResult {
        n_bins: n,
        fs_hz,
        df_hz,
        dc_value,
        fundamental_hz,
        fundamental_mag,
        fundamental_db,
        thd_pct,
        subharmonic_dbc,
        subharmonic_flag,
        top_peaks: peaks,
    })
}

// ============================================================================
// Waveform Measurement & Dual Cursor A/B Readout
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct WaveformMeasurement {
    pub signal: String,
    pub n_samples: usize,
    pub t_start: f64,
    pub t_end: f64,
    pub min: f64,
    pub max: f64,
    pub pk_pk: f64,
    pub avg: f64,
    pub rms: f64,
    pub cursor_a: Option<(f64, f64)>,
    pub cursor_b: Option<(f64, f64)>,
    pub dt_s: Option<f64>,
    pub freq_hz: Option<f64>,
    pub dv: Option<f64>,
}

fn interp_series(t: &[f64], y: &[f64], tq: f64) -> f64 {
    if tq <= t[0] {
        return y[0];
    }
    let last = t.len() - 1;
    if tq >= t[last] {
        return y[last];
    }
    let pos = t.partition_point(|&v| v < tq);
    if pos == 0 {
        return y[0];
    }
    let i0 = pos - 1;
    let i1 = pos;
    let dt = t[i1] - t[i0];
    if dt.abs() <= 1e-30 {
        return y[i0];
    }
    y[i0] + ((tq - t[i0]) / dt) * (y[i1] - y[i0])
}

pub fn measure_series(
    signal: &str,
    t: &[f64],
    y: &[f64],
    t_a: Option<f64>,
    t_b: Option<f64>,
) -> Option<WaveformMeasurement> {
    if t.len() < 2 || t.len() != y.len() {
        return None;
    }
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let mut area = 0.0_f64;
    let mut sq_area = 0.0_f64;
    for i in 0..t.len() {
        min_v = min_v.min(y[i]);
        max_v = max_v.max(y[i]);
        if i + 1 < t.len() {
            let dt = t[i + 1] - t[i];
            area += 0.5 * (y[i] + y[i + 1]) * dt;
            sq_area += 0.5 * (y[i] * y[i] + y[i + 1] * y[i + 1]) * dt;
        }
    }
    let span = (t[t.len() - 1] - t[0]).max(1e-30);
    let avg = area / span;
    let rms = (sq_area / span).max(0.0).sqrt();
    let cursor_a = t_a.map(|ta| (ta, interp_series(t, y, ta)));
    let cursor_b = t_b.map(|tb| (tb, interp_series(t, y, tb)));
    let (dt_s, freq_hz, dv) = match (cursor_a, cursor_b) {
        (Some((ta, va)), Some((tb, vb))) => {
            let dt = tb - ta;
            let f = if dt.abs() > 1e-15 { Some(1.0 / dt.abs()) } else { None };
            (Some(dt), f, Some(vb - va))
        }
        _ => (None, None, None),
    };
    Some(WaveformMeasurement {
        signal: signal.to_string(),
        n_samples: t.len(),
        t_start: t[0],
        t_end: t[t.len() - 1],
        min: min_v,
        max: max_v,
        pk_pk: max_v - min_v,
        avg,
        rms,
        cursor_a,
        cursor_b,
        dt_s,
        freq_hz,
        dv,
    })
}

// ============================================================================
// Parallel Design Optimizer (Multi-Parameter Coordinate Pattern Search)
// ============================================================================

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptParamSpec {
    pub name: String,
    pub min: f64,
    pub max: f64,
    #[serde(default)]
    pub log_scale: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptimizeRequest {
    pub params: Vec<OptParamSpec>,
    pub target_vout: Option<f64>,
    pub max_ripple_v: Option<f64>,
    pub min_phase_margin_deg: Option<f64>,
    pub min_efficiency_pct: Option<f64>,
    #[serde(default = "default_opt_iters")]
    pub max_iterations: usize,
}

fn default_opt_iters() -> usize {
    8
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptMetricsSnapshot {
    pub vout_avg: f64,
    pub vout_ripple_pp: f64,
    pub efficiency_pct: f64,
    pub max_eig_mag: f64,
    pub phase_margin_deg: Option<f64>,
    pub cost: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct OptimizeResult {
    pub converged: bool,
    pub evaluations: usize,
    pub elapsed_ms: f64,
    pub best_params: Vec<(String, f64)>,
    pub before: OptMetricsSnapshot,
    pub after: OptMetricsSnapshot,
    pub optimized_ir: CircuitIR,
}

fn evaluate_candidate(ir: &CircuitIR, req: &OptimizeRequest) -> Option<OptMetricsSnapshot> {
    let net = Netlist::from_ir(ir).ok()?;
    let pop = solve_pop_with(&net, &PopOptions::default());
    if !pop.converged {
        return None;
    }
    let stab = analyze_stability(&net, &pop, None);
    let m = &pop.metrics;

    // Optional AC phase margin evaluation only when requested
    let pm = if req.min_phase_margin_deg.is_some() {
        let fsw = net.switching_period().map(|p| 1.0 / p).unwrap_or(100e3);
        let ac_opt = AcOptions {
            f_start: 100.0,
            f_stop: (fsw * 0.45).max(5_000.0),
            points_per_decade: 20,
            ..Default::default()
        };
        let vref_id = net.devices.iter().find_map(|d| match d {
            Device::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => Some(id.clone()),
            _ => None,
        });
        if let Some(vid) = vref_id {
            sweep_loop_gain(&net, &pop, &vid, &ac_opt).phase_margin_deg
        } else {
            sweep_control_to_output(&net, &pop, &ac_opt).phase_margin_deg
        }
    } else {
        None
    };

    let mut cost = 0.0_f64;
    // Penalize instability heavily
    if stab.max_floquet_mag >= 0.98 {
        cost += 1_000.0 * (stab.max_floquet_mag - 0.95).max(0.05);
    }
    if let Some(tv) = req.target_vout {
        let err = (m.vout_avg - tv) / tv.abs().max(0.5);
        cost += 200.0 * err * err;
    }
    if let Some(mr) = req.max_ripple_v {
        if m.vout_ripple_pp > mr {
            let over = (m.vout_ripple_pp - mr) / mr.max(1e-4);
            cost += 80.0 * over * over;
        }
        // Small preference for lower ripple
        cost += 2.0 * (m.vout_ripple_pp / mr.max(1e-4));
    }
    if let Some(min_pm) = req.min_phase_margin_deg {
        match pm {
            Some(v) if v < min_pm => {
                let deficit = (min_pm - v) / 30.0;
                cost += 120.0 * deficit * deficit;
            }
            None => cost += 250.0,
            _ => {}
        }
    }
    if let Some(min_eff) = req.min_efficiency_pct {
        if m.efficiency_pct < min_eff {
            let def = (min_eff - m.efficiency_pct) / 5.0;
            cost += 40.0 * def * def;
        }
        cost += 0.1 * (100.0 - m.efficiency_pct).max(0.0);
    }

    Some(OptMetricsSnapshot {
        vout_avg: m.vout_avg,
        vout_ripple_pp: m.vout_ripple_pp,
        efficiency_pct: m.efficiency_pct,
        max_eig_mag: stab.max_floquet_mag,
        phase_margin_deg: pm,
        cost,
    })
}

fn apply_param_vec(base: &CircuitIR, specs: &[OptParamSpec], vals: &[f64]) -> CircuitIR {
    let mut ir = base.clone();
    for (spec, &v) in specs.iter().zip(vals.iter()) {
        // Support both global parameter names and "ID.field" element fields
        if let Some((id, field)) = spec.name.split_once('.') {
            for e in &mut ir.elements {
                match e {
                    Element::Compensator {
                        id: eid,
                        f_ugf,
                        f_z1,
                        f_p1,
                        f_z2,
                        f_p2,
                        ..
                    } if eid == id => match field {
                        "f_ugf" => *f_ugf = NumExpr::Number(v),
                        "f_z1" => *f_z1 = Some(NumExpr::Number(v)),
                        "f_p1" => *f_p1 = Some(NumExpr::Number(v)),
                        "f_z2" => *f_z2 = Some(NumExpr::Number(v)),
                        "f_p2" => *f_p2 = Some(NumExpr::Number(v)),
                        _ => {}
                    },
                    Element::Inductor { id: eid, l, .. } if eid == id && field == "l" => {
                        *l = NumExpr::Number(v);
                    }
                    Element::Capacitor { id: eid, c, .. } if eid == id && field == "c" => {
                        *c = NumExpr::Number(v);
                    }
                    Element::Resistor { id: eid, r, .. } if eid == id && field == "r" => {
                        *r = NumExpr::Number(v);
                    }
                    Element::Gain { id: eid, k, .. } if eid == id && field == "k" => {
                        *k = NumExpr::Number(v);
                    }
                    Element::Integrator { id: eid, k, .. } if eid == id && field == "k" => {
                        *k = NumExpr::Number(v);
                    }
                    _ => {}
                }
            }
        } else {
            ir.parameters.insert(spec.name.clone(), v);
        }
    }
    ir
}

fn read_initial_param(ir: &CircuitIR, spec: &OptParamSpec) -> f64 {
    if let Some((id, field)) = spec.name.split_once('.') {
        for e in &ir.elements {
            let ev = |ex: &NumExpr| crate::netlist::eval(ex, &ir.parameters).ok();
            let got = match e {
                Element::Compensator {
                    id: eid,
                    f_ugf,
                    f_z1,
                    f_p1,
                    f_z2,
                    f_p2,
                    ..
                } if eid == id => match field {
                    "f_ugf" => ev(f_ugf),
                    "f_z1" => f_z1.as_ref().and_then(ev),
                    "f_p1" => f_p1.as_ref().and_then(ev),
                    "f_z2" => f_z2.as_ref().and_then(ev),
                    "f_p2" => f_p2.as_ref().and_then(ev),
                    _ => None,
                },
                Element::Inductor { id: eid, l, .. } if eid == id && field == "l" => ev(l),
                Element::Capacitor { id: eid, c, .. } if eid == id && field == "c" => ev(c),
                Element::Resistor { id: eid, r, .. } if eid == id && field == "r" => ev(r),
                Element::Gain { id: eid, k, .. } if eid == id && field == "k" => ev(k),
                Element::Integrator { id: eid, k, .. } if eid == id && field == "k" => ev(k),
                _ => None,
            };
            if let Some(v) = got {
                return v.clamp(spec.min, spec.max);
            }
        }
    }
    if let Some(&v) = ir.parameters.get(&spec.name) {
        return v.clamp(spec.min, spec.max);
    }
    if spec.log_scale && spec.min > 0.0 && spec.max > 0.0 {
        (spec.min * spec.max).sqrt()
    } else {
        0.5 * (spec.min + spec.max)
    }
}

pub fn optimize_design(base_ir: &CircuitIR, req: &OptimizeRequest) -> Result<OptimizeResult, String> {
    if req.params.is_empty() {
        return Err("optimize_design requires at least one parameter in params".into());
    }
    let t0 = Instant::now();
    let x0: Vec<f64> = req.params.iter().map(|p| read_initial_param(base_ir, p)).collect();
    let before = evaluate_candidate(base_ir, req)
        .ok_or_else(|| "baseline circuit failed to converge in POP".to_string())?;
    let mut best_x = x0;
    let mut best_snap = before.clone();
    let mut evals = 1usize;

    // Work in normalized [0, 1] coordinates (log or linear)
    let to_u = |p: &OptParamSpec, v: f64| -> f64 {
        if p.log_scale && p.min > 0.0 && p.max > p.min {
            ((v.clamp(p.min, p.max) / p.min).ln() / (p.max / p.min).ln()).clamp(0.0, 1.0)
        } else {
            ((v - p.min) / (p.max - p.min).max(1e-30)).clamp(0.0, 1.0)
        }
    };
    let from_u = |p: &OptParamSpec, u: f64| -> f64 {
        let uc = u.clamp(0.0, 1.0);
        if p.log_scale && p.min > 0.0 && p.max > p.min {
            p.min * (p.max / p.min).powf(uc)
        } else {
            p.min + uc * (p.max - p.min)
        }
    };

    let mut best_u: Vec<f64> = req
        .params
        .iter()
        .zip(&best_x)
        .map(|(p, &v)| to_u(p, v))
        .collect();
    let mut step = 0.28_f64;
    let max_iters = req.max_iterations.clamp(1, 20);

    for _iter in 0..max_iters {
        let mut cands_u: Vec<Vec<f64>> = Vec::new();
        for d in 0..req.params.len() {
            for &sgn in &[-1.0_f64, 1.0_f64] {
                let nu = (best_u[d] + sgn * step).clamp(0.0, 1.0);
                if (nu - best_u[d]).abs() > 1e-4 {
                    let mut c = best_u.clone();
                    c[d] = nu;
                    cands_u.push(c);
                }
            }
        }
        if cands_u.is_empty() {
            break;
        }
        evals += cands_u.len();
        let results: Vec<(Vec<f64>, Vec<f64>, Option<OptMetricsSnapshot>)> = cands_u
            .into_par_iter()
            .map(|u| {
                let xv: Vec<f64> = req
                    .params
                    .iter()
                    .zip(&u)
                    .map(|(p, &uv)| from_u(p, uv))
                    .collect();
                let cand_ir = apply_param_vec(base_ir, &req.params, &xv);
                let snap = evaluate_candidate(&cand_ir, req);
                (u, xv, snap)
            })
            .collect();

        let mut improved = false;
        for (u, xv, snap_opt) in results {
            if let Some(snap) = snap_opt {
                if snap.cost + 1e-9 < best_snap.cost {
                    best_snap = snap;
                    best_u = u;
                    best_x = xv;
                    improved = true;
                }
            }
        }
        if !improved {
            step *= 0.5;
            if step < 0.02 {
                break;
            }
        }
    }

    let optimized_ir = apply_param_vec(base_ir, &req.params, &best_x);
    let best_params = req
        .params
        .iter()
        .zip(best_x)
        .map(|(p, v)| (p.name.clone(), v))
        .collect();

    Ok(OptimizeResult {
        converged: true,
        evaluations: evals,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1000.0,
        best_params,
        before,
        after: best_snap,
        optimized_ir,
    })
}

/// Update an existing `Element::Compensator` on `ir` (matching `comp_id` or the first one),
/// returning the updated element ID.
pub fn apply_compensator_to_ir(
    ir: &mut CircuitIR,
    spec: &CompensatorSpec,
    comp_id: Option<&str>,
) -> Result<String, String> {
    let ct = norm_comp_type(&spec.comp_type).to_string();
    for e in &mut ir.elements {
        if let Element::Compensator {
            id,
            comp_type,
            f_ugf,
            f_z1,
            f_p1,
            f_z2,
            f_p2,
            r1_ref,
            ..
        } = e
        {
            if comp_id.map_or(true, |cid| cid == id) {
                *comp_type = ct;
                *f_ugf = NumExpr::Number(spec.f_ugf_hz);
                *f_z1 = spec.f_z1_hz.map(NumExpr::Number);
                *f_p1 = spec.f_p1_hz.map(NumExpr::Number);
                *f_z2 = spec.f_z2_hz.map(NumExpr::Number);
                *f_p2 = spec.f_p2_hz.map(NumExpr::Number);
                *r1_ref = spec.r1_ohm;
                return Ok(id.clone());
            }
        }
    }
    Err("no Compensator element found in circuit (add a Compensator block first)".into())
}

/// Extract (t, y) waveform series for a signal name ("vout", "il", "iin", or probe name) from a POP steady-state window.
pub fn extract_pop_waveform_series(
    ir: &CircuitIR,
    signal: &str,
    cycles: usize,
) -> Result<(Vec<f64>, Vec<f64>), String> {
    let diags = velopwl_ir::validate(ir);
    if !diags.is_empty() {
        return Err(diags
            .into_iter()
            .map(|d| d.message)
            .collect::<Vec<_>>()
            .join("; "));
    }
    let net = Netlist::from_ir(ir)?;
    let mut pop = solve_pop_with(&net, &PopOptions::default());
    if !pop.converged {
        let relaxed = PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            ..PopOptions::default()
        };
        let q = solve_pop_with(&net, &relaxed);
        if q.converged {
            pop = q;
        }
    }
    if !pop.converged {
        return Err("POP did not converge".into());
    }
    let period = pop
        .period
        .or_else(|| net.switching_period())
        .ok_or_else(|| "circuit has no switching period".to_string())?;
    let n_cyc = cycles.clamp(1, 20);
    let (samples, probe_names, probe_series) = if (n_cyc == 1 || pop.triggered) && !pop.one_cycle_samples.is_empty() {
        if n_cyc == 1 {
            (
                pop.one_cycle_samples,
                pop.one_cycle_probe_names,
                pop.one_cycle_probe_series,
            )
        } else {
            // Tile exact 1-cycle triggered POP waveform cleanly for multi-cycle FFT
            let base = &pop.one_cycle_samples;
            let t0 = base.first().map(|s| s.t).unwrap_or(0.0);
            let mut ts = Vec::with_capacity(base.len() * n_cyc);
            let mut ps: Vec<Vec<f64>> = pop
                .one_cycle_probe_series
                .iter()
                .map(|v| Vec::with_capacity(v.len() * n_cyc))
                .collect();
            for c in 0..n_cyc {
                let start = if c == 0 { 0 } else { 1 };
                let off = (c as f64) * period;
                for i in start..base.len() {
                    let mut s = base[i];
                    s.t = (s.t - t0) + off;
                    ts.push(s);
                    for (pi, series) in pop.one_cycle_probe_series.iter().enumerate() {
                        if let Some(&val) = series.get(i) {
                            ps[pi].push(val);
                        }
                    }
                }
            }
            (ts, pop.one_cycle_probe_names, ps)
        }
    } else {
        let st = crate::pop::state_from_vec(&net, &pop.steady_state_vec, net.options.t_start);
        let (tr, _) = crate::transient::run_transient_from(
            &net,
            st,
            net.options.t_start + period * (n_cyc as f64),
            true,
        );
        (tr.samples, tr.probe_names, tr.probe_series)
    };
    let t: Vec<f64> = samples.iter().map(|s| s.t).collect();
    let key = signal.trim().to_ascii_lowercase();
    let y: Vec<f64> = match key.as_str() {
        "vout" | "v(out)" | "v(vout)" => samples.iter().map(|s| s.vout).collect(),
        "il" | "i(l1)" => samples.iter().map(|s| s.il).collect(),
        "iin" => samples.iter().map(|s| s.iin).collect(),
        _ => {
            if let Some(pos) = probe_names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(signal.trim()))
            {
                probe_series[pos].clone()
            } else {
                return Err(format!(
                    "signal '{}' not found (available: vout, il, iin, {:?})",
                    signal, probe_names
                ));
            }
        }
    };
    Ok((t, y))
}
