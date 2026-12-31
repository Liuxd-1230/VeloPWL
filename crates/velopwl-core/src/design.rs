//! M12: Spec-to-Circuit Power Converter Synthesizer & Engineering Design Review Report Generator.

use crate::ac::{sweep_control_to_output, sweep_loop_gain, AcOptions, AcResult};
use crate::compensator::{
    apply_compensator_to_ir, design_compensator_closed_loop, design_k_factor, extract_plant_bode,
    synthesize_rc_bom, CompDesignResult, CompensatorSpec, RcNetworkBom,
};
use crate::metrics::Metrics;
use crate::montecarlo::{
    run_monte_carlo, MonteCarloRequest, MonteCarloResult, MonteCarloSpecs, ParamTolerance,
};
use crate::netlist::{eval, Netlist};
use crate::pop::{solve_pop_with, PopOptions};
use crate::stability::{analyze_stability, StabilityReport};
use crate::step::{run_step_response, StepResponseRequest, StepResponseResult};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::f64::consts::PI;
use std::time::Instant;
use velopwl_ir::{
    Analysis, CircuitIR, Element, Meta, NumExpr, OnOff, SwitchControl, TransientAnalysis, Waveform,
};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignSpec {
    /// "auto" | "buck" | "boost" | "flyback"
    #[serde(default = "default_topology")]
    pub topology: String,
    #[serde(default = "default_vin")]
    pub vin: f64,
    #[serde(default = "default_vout")]
    pub vout: f64,
    #[serde(default = "default_iout")]
    pub iout: f64,
    #[serde(default = "default_fsw")]
    pub fsw_hz: f64,
    /// Target peak-to-peak output voltage ripple as % of Vout (default 1.0%)
    #[serde(default = "default_ripple_pct")]
    pub max_ripple_pct: f64,
    /// Target closed-loop phase margin in degrees (default 55 deg)
    #[serde(default = "default_pm_deg")]
    pub target_pm_deg: f64,
    /// Optional explicit crossover frequency (Hz); auto-selected safely if omitted
    #[serde(default)]
    pub target_fc_hz: Option<f64>,
    /// Load step magnitude as % of rated Iout for transient sign-off (default 50%)
    #[serde(default = "default_load_step_pct")]
    pub load_step_pct: f64,
    /// Reference feedback resistor R1 for op-amp RC BOM calculation (default 10 kOhm)
    #[serde(default = "default_r1_ohm")]
    pub r1_ohm: f64,
    /// Whether to run parallel Monte Carlo tolerance yield sign-off
    #[serde(default = "default_run_mc")]
    pub run_monte_carlo: bool,
    #[serde(default = "default_mc_samples")]
    pub mc_samples: usize,
    #[serde(default)]
    pub name: Option<String>,
    /// Preferred values for energy-storage parts, applied before loop design.
    #[serde(default)]
    pub preferred_series: Option<String>,
}

fn default_topology() -> String {
    "auto".to_string()
}
fn default_vin() -> f64 {
    24.0
}
fn default_vout() -> f64 {
    5.0
}
fn default_iout() -> f64 {
    3.0
}
fn default_fsw() -> f64 {
    200_000.0
}
fn default_ripple_pct() -> f64 {
    1.0
}
fn default_pm_deg() -> f64 {
    55.0
}
fn default_load_step_pct() -> f64 {
    50.0
}
fn default_r1_ohm() -> f64 {
    10_000.0
}
fn default_run_mc() -> bool {
    true
}
fn default_mc_samples() -> usize {
    24
}

impl Default for DesignSpec {
    fn default() -> Self {
        Self {
            topology: default_topology(),
            vin: default_vin(),
            vout: default_vout(),
            iout: default_iout(),
            fsw_hz: default_fsw(),
            max_ripple_pct: default_ripple_pct(),
            target_pm_deg: default_pm_deg(),
            target_fc_hz: None,
            load_step_pct: default_load_step_pct(),
            r1_ohm: default_r1_ohm(),
            run_monte_carlo: default_run_mc(),
            mc_samples: default_mc_samples(),
            preferred_series: None,
            name: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignoffCheck {
    pub id: String,
    pub label: String,
    pub target: String,
    pub actual: String,
    pub passed: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AcSummaryLite {
    pub mode: String,
    pub dc_gain_db: f64,
    pub fc_hz: Option<f64>,
    pub phase_margin_deg: Option<f64>,
    pub gain_margin_db: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignSynthesisReport {
    pub topology: String,
    pub elapsed_ms: f64,
    pub circuit: CircuitIR,
    pub sizing_notes: Vec<String>,
    pub compensator: CompDesignResult,
    pub metrics: Metrics,
    pub ac: AcSummaryLite,
    pub stability: StabilityReport,
    pub step_response: Option<StepResponseResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub step_error: Option<String>,
    pub monte_carlo: Option<MonteCarloResult>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub monte_carlo_error: Option<String>,
    pub checks: Vec<SignoffCheck>,
    pub all_passed: bool,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BomItem {
    pub id: String,
    pub kind: String,
    pub value: String,
    pub notes: String,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DesignReportOutput {
    pub title: String,
    pub elapsed_ms: f64,
    pub markdown: String,
    pub html: String,
    pub bom: Vec<BomItem>,
    pub rc_bom: Option<RcNetworkBom>,
    pub checks: Vec<SignoffCheck>,
    pub all_passed: bool,
}

fn preferred(v: f64, series: &str) -> f64 {
    const E24: &[u16] = &[
        100, 110, 120, 130, 150, 160, 180, 200, 220, 240, 270, 300, 330, 360, 390, 430, 470, 510, 560, 620,
        680, 750, 820, 910, 1000,
    ];
    const E96: &[u16] = &[
        100, 102, 105, 107, 110, 113, 115, 118, 121, 124, 127, 130, 133, 137, 140, 143, 147, 150, 154, 158,
        162, 165, 169, 174, 178, 182, 187, 191, 196, 200, 205, 210, 215, 221, 226, 232, 237, 243, 249, 255,
        261, 267, 274, 280, 287, 294, 301, 309, 316, 324, 332, 340, 348, 357, 365, 374, 383, 392, 402, 412,
        422, 432, 442, 453, 464, 475, 487, 499, 511, 523, 536, 549, 562, 576, 590, 604, 619, 634, 649, 665,
        681, 698, 715, 732, 750, 768, 787, 806, 825, 845, 866, 887, 909, 931, 953, 976, 1000,
    ];
    let values = match series {
        "E24" => E24,
        "E96" => E96,
        _ => return round_eng(v),
    };
    let scale = 10.0_f64.powi(v.log10().floor() as i32 - 2);
    values
        .iter()
        .map(|&x| scale * f64::from(x))
        .min_by(|a, b| (a - v).abs().total_cmp(&(b - v).abs()))
        .unwrap_or(v)
}

fn round_eng(v: f64) -> f64 {
    if !v.is_finite() || v == 0.0 {
        return v;
    }
    let exp = v.abs().log10().floor();
    let scale = 10.0_f64.powf(exp - 2.0);
    (v / scale).round() * scale
}

fn fmt_si(v: f64, unit: &str) -> String {
    if !v.is_finite() {
        return format!("— {unit}");
    }
    let a = v.abs();
    let (sc, pre) = if a >= 1e6 {
        (1e6, "M")
    } else if a >= 1e3 {
        (1e3, "k")
    } else if a >= 1.0 || a == 0.0 {
        (1.0, "")
    } else if a >= 1e-3 {
        (1e-3, "m")
    } else if a >= 1e-6 {
        (1e-6, "u")
    } else if a >= 1e-9 {
        (1e-9, "n")
    } else {
        (1e-12, "p")
    };
    format!("{:.3} {}{}", v / sc, pre, unit)
}

fn resolve_topology(spec: &DesignSpec) -> &'static str {
    match spec.topology.trim().to_ascii_lowercase().as_str() {
        "buck" => "buck",
        "boost" => "boost",
        "flyback" => "flyback",
        _ => {
            if spec.vout > spec.vin * 1.05 {
                "boost"
            } else {
                "buck"
            }
        }
    }
}

fn pop_auto(net: &Netlist) -> crate::pop::PopResult {
    let p = solve_pop_with(net, &PopOptions::default());
    if p.converged {
        return p;
    }
    let relaxed = PopOptions {
        tol: 5.0e-3,
        rel_tol: 1.0e-3,
        max_iter: 40,
        ..Default::default()
    };
    let p2 = solve_pop_with(net, &relaxed);
    if p2.converged || p2.residual_norm < p.residual_norm {
        p2
    } else {
        p
    }
}

/// Synthesize a complete, closed-loop compensated power converter from high-level electrical specs
/// and run automated POP + AC + Stability + Load Step + Monte Carlo sign-off.
pub fn synthesize_converter(spec: &DesignSpec) -> Result<DesignSynthesisReport, String> {
    let t0 = Instant::now();
    if spec.vin <= 0.5 || spec.vout <= 0.3 || spec.iout <= 0.01 || spec.fsw_hz < 10_000.0 {
        return Err("设计规格非法：请确保 Vin > 0.5V, Vout > 0.3V, Iout > 0.01A, fsw >= 10kHz".into());
    }

    let topo = resolve_topology(spec);
    if topo == "buck" && spec.vout >= spec.vin * 0.92 {
        return Err(format!(
            "Buck 拓扑要求 Vout < 0.92 * Vin（当前 Vin={}V, Vout={}V），请选择 auto/boost/flyback",
            spec.vin, spec.vout
        ));
    }
    if topo == "boost" && spec.vout <= spec.vin * 1.08 {
        return Err(format!(
            "Boost 拓扑要求 Vout > 1.08 * Vin（当前 Vin={}V, Vout={}V），请选择 auto/buck/flyback",
            spec.vin, spec.vout
        ));
    }

    let r_load = round_eng(spec.vout / spec.iout);
    let dv_target = (spec.vout * (spec.max_ripple_pct.clamp(0.05, 10.0) / 100.0)).max(2e-3);
    let fsw = spec.fsw_hz.clamp(20_000.0, 2_000_000.0);
    let p_out = spec.vout * spec.iout;

    let series = spec.preferred_series.as_deref().unwrap_or("");
    if !matches!(series, "" | "E24" | "E96") {
        return Err("元件系列仅支持 E24 或 E96".into());
    }
    let storage_value = |v| preferred(v, series);
    let mut notes = Vec::new();
    if !series.is_empty() {
        notes.push(format!(
            "电感与输出电容采用 {series} 标称值。补偿器和签核指标均按选定值重算。"
        ));
    }
    let (mut ir, comp_type, target_fc) = match topo {
        "buck" => {
            let d = (spec.vout / spec.vin).clamp(0.08, 0.88);
            let di_l = (0.30 * spec.iout).max(0.15);
            let l_val = storage_value(((spec.vout * (1.0 - d)) / (fsw * di_l)).clamp(1e-6, 10e-3));
            let c_cap = (di_l / (8.0 * fsw * (dv_target * 0.55))).max(47e-6);
            let c_val = storage_value(c_cap.clamp(47e-6, 4700e-6));
            let esr_val = round_eng((0.35 * dv_target / di_l).clamp(0.008, 0.04));
            let dcr_val = round_eng((0.008 * spec.vout / spec.iout).clamp(0.008, 0.08));
            let i_sat = round_eng((spec.iout + 0.5 * di_l) * 1.8);
            let l_sat = round_eng(l_val * 0.28);
            let ron_sw = round_eng((0.015 * spec.vin / spec.iout.max(0.5)).clamp(0.015, 0.12));
            let f_lc = 1.0 / (2.0 * PI * (l_val * c_val).sqrt());
            let fc = spec
                .target_fc_hz
                .unwrap_or_else(|| (fsw / 16.0).max(f_lc * 2.2).min(fsw * 0.10))
                .clamp(500.0, fsw * 0.12);

            notes.push(format!(
                "Buck 拓扑自动选型：D≈{:.1}%, ΔIL≈{:.2}A (30%), L={}, C={} (ESR {}), f_LC={}",
                d * 100.0,
                di_l,
                fmt_si(l_val, "H"),
                fmt_si(c_val, "F"),
                fmt_si(esr_val, "Ω"),
                fmt_si(f_lc, "Hz")
            ));
            notes.push(format!(
                "Type III 补偿目标：fc={}, PM={:.0}°（高于 LC 谐振点以提供快速负载瞬态响应）",
                fmt_si(fc, "Hz"),
                spec.target_pm_deg
            ));

            let mut params = BTreeMap::new();
            params.insert("Vin".into(), spec.vin);
            params.insert("L".into(), l_val);
            params.insert("C".into(), c_val);
            params.insert("Rload".into(), r_load);
            params.insert("Fsw".into(), fsw);

            let ir = CircuitIR {
                schema_version: "0.1.0".into(),
                meta: Meta {
                    name: spec
                        .name
                        .clone()
                        .unwrap_or_else(|| format!("wiz-buck-{}v-to-{}v", spec.vin as i64, spec.vout as i64)),
                    description: format!(
                        "Auto-synthesized {:.1}V -> {:.2}V @ {:.2}A Closed-Loop Buck (Type III)",
                        spec.vin, spec.vout, spec.iout
                    ),
                    tags: vec!["wizard".into(), "buck".into()],
                },
                ground: "gnd".into(),
                nodes: vec![
                    "gnd".into(),
                    "vin".into(),
                    "sw".into(),
                    "vout".into(),
                    "vref".into(),
                ],
                signals: vec!["dctrl".into(), "ramp".into(), "gate".into()],
                parameters: params,
                elements: vec![
                    Element::Vsource {
                        id: "V1".into(),
                        p: "vin".into(),
                        n: "gnd".into(),
                        waveform: Waveform::Dc {
                            value: NumExpr::Param("$Vin".into()),
                        },
                    },
                    Element::PwlSwitch {
                        id: "S1".into(),
                        p: "vin".into(),
                        n: "sw".into(),
                        control: SwitchControl::Signal {
                            signal: "gate".into(),
                            vth: 0.5,
                        },
                        on: OnOff {
                            r: NumExpr::Number(ron_sw),
                        },
                        off: OnOff {
                            r: NumExpr::Number(1e7),
                        },
                        t_rise: Some(NumExpr::Number(15e-9)),
                        t_fall: Some(NumExpr::Number(15e-9)),
                        c_oss: Some(NumExpr::Number(120e-12)),
                    },
                    Element::Diode {
                        id: "D1".into(),
                        anode: "gnd".into(),
                        cathode: "sw".into(),
                        vf: NumExpr::Number(0.35),
                        ron: NumExpr::Number(0.03),
                        roff: NumExpr::Number(1e7),
                    },
                    Element::Inductor {
                        id: "L1".into(),
                        p: "sw".into(),
                        n: "vout".into(),
                        l: NumExpr::Param("$L".into()),
                        dcr: Some(NumExpr::Number(dcr_val)),
                        i_sat: Some(NumExpr::Number(i_sat)),
                        l_sat: Some(NumExpr::Number(l_sat)),
                        ic: spec.iout,
                    },
                    Element::Capacitor {
                        id: "C1".into(),
                        p: "vout".into(),
                        n: "gnd".into(),
                        c: NumExpr::Param("$C".into()),
                        esr: Some(NumExpr::Number(esr_val)),
                        esl: None,
                        ic: spec.vout,
                    },
                    Element::Resistor {
                        id: "R1".into(),
                        p: "vout".into(),
                        n: "gnd".into(),
                        r: NumExpr::Param("$Rload".into()),
                    },
                    Element::Vsource {
                        id: "VREF".into(),
                        p: "vref".into(),
                        n: "gnd".into(),
                        waveform: Waveform::Dc {
                            value: NumExpr::Number(spec.vout),
                        },
                    },
                    Element::Compensator {
                        id: "COMP1".into(),
                        comp_type: "type3".into(),
                        vref: "vref".into(),
                        vfb: "vout".into(),
                        out: "dctrl".into(),
                        f_ugf: NumExpr::Number(fc * 0.25),
                        f_z1: Some(NumExpr::Number(f_lc * 0.75)),
                        f_p1: Some(NumExpr::Number(fsw * 0.35)),
                        f_z2: Some(NumExpr::Number(f_lc * 1.0)),
                        f_p2: Some(NumExpr::Number(fsw * 0.45)),
                        lo: NumExpr::Number(0.05),
                        hi: NumExpr::Number(0.92),
                        ic: d,
                        r1_ref: spec.r1_ohm,
                    },
                    Element::Sawtooth {
                        id: "RAMP".into(),
                        out: "ramp".into(),
                        freq: NumExpr::Param("$Fsw".into()),
                        amp: NumExpr::Number(1.0),
                        offset: 0.0,
                        phase_deg: 0.0,
                    },
                    Element::Comparator {
                        id: "CMP1".into(),
                        inp: "dctrl".into(),
                        inn: "ramp".into(),
                        out: "gate".into(),
                        voh: 1.0,
                        vol: 0.0,
                        hyst: 0.0,
                    },
                ],
                analyses: vec![Analysis::Transient(TransientAnalysis {
                    id: "tran".into(),
                    t_start: 0.0,
                    t_end: (100.0 / fsw).min(2e-3),
                    h_init: 1e-9,
                    h_min: 1e-12,
                    h_max: (1.0 / (fsw * 60.0)).min(50e-9),
                    metrics_window_cycles: 4,
                    probes: vec![
                        "v(vout)".into(),
                        "i(L1)".into(),
                        "v(sw)".into(),
                        "s(dctrl)".into(),
                    ],
                })],
                layout: BTreeMap::new(),
                regions: Vec::new(),
                wire_offsets: BTreeMap::new(),
                groups: Vec::new(),
            };
            (ir, "type3", fc)
        }
        "boost" => {
            let d = (1.0 - spec.vin / spec.vout).clamp(0.12, 0.78);
            let i_l = spec.iout / (1.0 - d);
            let di_l = (0.30 * i_l).max(0.15);
            let l_val = storage_value(((spec.vin * d) / (fsw * di_l)).clamp(2e-6, 10e-3));
            let c_cap = ((spec.iout * d) / (fsw * (dv_target * 0.45))).max(15e-6);
            let c_val = storage_value(c_cap.clamp(15e-6, 4700e-6));
            let esr_val = round_eng((0.35 * dv_target / i_l.max(0.5)).clamp(0.008, 0.05));
            let dcr_val = round_eng((0.008 * spec.vin / i_l.max(0.5)).clamp(0.008, 0.08));
            let f_rhpz = (r_load * (1.0 - d).powi(2)) / (2.0 * PI * l_val);
            let fc = spec
                .target_fc_hz
                .unwrap_or_else(|| (f_rhpz / 5.0).min(fsw / 18.0))
                .clamp(250.0, (f_rhpz * 0.25).max(300.0));

            notes.push(format!(
                "Boost 拓扑自动选型：D≈{:.1}%, IL_avg≈{:.2}A, L={}, C={} (ESR {}), RHPZ≈{}",
                d * 100.0,
                i_l,
                fmt_si(l_val, "H"),
                fmt_si(c_val, "F"),
                fmt_si(esr_val, "Ω"),
                fmt_si(f_rhpz, "Hz")
            ));
            notes.push(format!(
                "为规避右半平面零点 (RHPZ) 相位拖累，Type III 穿越频率自动限制在 fc={} (≈ f_RHPZ/5)",
                fmt_si(fc, "Hz")
            ));

            let mut params = BTreeMap::new();
            params.insert("Vin".into(), spec.vin);
            params.insert("L".into(), l_val);
            params.insert("C".into(), c_val);
            params.insert("Rload".into(), r_load);
            params.insert("Fsw".into(), fsw);

            let ir = CircuitIR {
                schema_version: "0.1.0".into(),
                meta: Meta {
                    name: spec.name.clone().unwrap_or_else(|| {
                        format!("wiz-boost-{}v-to-{}v", spec.vin as i64, spec.vout as i64)
                    }),
                    description: format!(
                        "Auto-synthesized {:.1}V -> {:.2}V @ {:.2}A Closed-Loop Boost (Type III)",
                        spec.vin, spec.vout, spec.iout
                    ),
                    tags: vec!["wizard".into(), "boost".into()],
                },
                ground: "gnd".into(),
                nodes: vec![
                    "gnd".into(),
                    "vin".into(),
                    "sw".into(),
                    "vout".into(),
                    "vref".into(),
                ],
                signals: vec!["dctrl".into(), "ramp".into(), "gate".into()],
                parameters: params,
                elements: vec![
                    Element::Vsource {
                        id: "V1".into(),
                        p: "vin".into(),
                        n: "gnd".into(),
                        waveform: Waveform::Dc {
                            value: NumExpr::Param("$Vin".into()),
                        },
                    },
                    Element::Inductor {
                        id: "L1".into(),
                        p: "vin".into(),
                        n: "sw".into(),
                        l: NumExpr::Param("$L".into()),
                        dcr: Some(NumExpr::Number(dcr_val)),
                        i_sat: None,
                        l_sat: None,
                        ic: i_l,
                    },
                    Element::PwlSwitch {
                        id: "S1".into(),
                        p: "sw".into(),
                        n: "gnd".into(),
                        control: SwitchControl::Signal {
                            signal: "gate".into(),
                            vth: 0.5,
                        },
                        on: OnOff {
                            r: NumExpr::Number(0.03),
                        },
                        off: OnOff {
                            r: NumExpr::Number(1e7),
                        },
                        t_rise: Some(NumExpr::Number(18e-9)),
                        t_fall: Some(NumExpr::Number(18e-9)),
                        c_oss: Some(NumExpr::Number(150e-12)),
                    },
                    Element::Diode {
                        id: "D1".into(),
                        anode: "sw".into(),
                        cathode: "vout".into(),
                        vf: NumExpr::Number(0.45),
                        ron: NumExpr::Number(0.04),
                        roff: NumExpr::Number(1e7),
                    },
                    Element::Capacitor {
                        id: "C1".into(),
                        p: "vout".into(),
                        n: "gnd".into(),
                        c: NumExpr::Param("$C".into()),
                        esr: Some(NumExpr::Number(esr_val)),
                        esl: None,
                        ic: spec.vout,
                    },
                    Element::Resistor {
                        id: "R1".into(),
                        p: "vout".into(),
                        n: "gnd".into(),
                        r: NumExpr::Param("$Rload".into()),
                    },
                    Element::Vsource {
                        id: "VREF".into(),
                        p: "vref".into(),
                        n: "gnd".into(),
                        waveform: Waveform::Dc {
                            value: NumExpr::Number(spec.vout),
                        },
                    },
                    Element::Compensator {
                        id: "COMP1".into(),
                        comp_type: "type3".into(),
                        vref: "vref".into(),
                        vfb: "vout".into(),
                        out: "dctrl".into(),
                        f_ugf: NumExpr::Number(fc * 0.25),
                        f_z1: Some(NumExpr::Number(fc * 0.3)),
                        f_p1: Some(NumExpr::Number(fc * 4.0)),
                        f_z2: Some(NumExpr::Number(fc * 0.3)),
                        f_p2: Some(NumExpr::Number(fc * 4.0)),
                        lo: NumExpr::Number(0.05),
                        hi: NumExpr::Number(0.84),
                        ic: d,
                        r1_ref: spec.r1_ohm,
                    },
                    Element::Sawtooth {
                        id: "RAMP".into(),
                        out: "ramp".into(),
                        freq: NumExpr::Param("$Fsw".into()),
                        amp: NumExpr::Number(1.0),
                        offset: 0.0,
                        phase_deg: 0.0,
                    },
                    Element::Comparator {
                        id: "CMP1".into(),
                        inp: "dctrl".into(),
                        inn: "ramp".into(),
                        out: "gate".into(),
                        voh: 1.0,
                        vol: 0.0,
                        hyst: 0.0,
                    },
                ],
                analyses: vec![Analysis::Transient(TransientAnalysis {
                    id: "tran".into(),
                    t_start: 0.0,
                    t_end: (120.0 / fsw).min(2.5e-3),
                    h_init: 1e-9,
                    h_min: 1e-12,
                    h_max: (1.0 / (fsw * 60.0)).min(50e-9),
                    metrics_window_cycles: 4,
                    probes: vec![
                        "v(vout)".into(),
                        "i(L1)".into(),
                        "v(sw)".into(),
                        "s(dctrl)".into(),
                    ],
                })],
                layout: BTreeMap::new(),
                regions: Vec::new(),
                wire_offsets: BTreeMap::new(),
                groups: Vec::new(),
            };
            (ir, "type3", fc)
        }
        _ => {
            // Isolated Flyback
            let d = 0.42_f64;
            let n_ratio = round_eng(((spec.vout + 0.5) * (1.0 - d) / (spec.vin * d)).clamp(0.05, 4.0));
            let i_m_avg = (p_out / (0.9 * spec.vin * d)).max(0.2);
            let di_m = 0.35 * i_m_avg;
            let lm = storage_value(((spec.vin * d) / (fsw * di_m)).clamp(10e-6, 10e-3));
            let c_val = storage_value(((spec.iout * d) / (fsw * (dv_target * 0.45))).clamp(22e-6, 4700e-6));
            let esr_val = round_eng((0.35 * dv_target / spec.iout.max(0.5)).clamp(0.008, 0.05));
            let f_rhpz = (r_load * (1.0 - d).powi(2)) / (2.0 * PI * lm * n_ratio * n_ratio * d);
            let fc = spec
                .target_fc_hz
                .unwrap_or_else(|| (f_rhpz / 5.0).min(fsw / 20.0))
                .clamp(250.0, (f_rhpz * 0.22).max(300.0));

            notes.push(format!(
                "Flyback 隔离拓扑自动选型：匝比 Ns/Np={:.3}, Lm={}, C={} (ESR {}), RHPZ≈{}",
                n_ratio,
                fmt_si(lm, "H"),
                fmt_si(c_val, "F"),
                fmt_si(esr_val, "Ω"),
                fmt_si(f_rhpz, "Hz")
            ));

            let mut params = BTreeMap::new();
            params.insert("Vin".into(), spec.vin);
            params.insert("Lm".into(), lm);
            params.insert("C".into(), c_val);
            params.insert("Rload".into(), r_load);
            params.insert("Fsw".into(), fsw);

            let ir = CircuitIR {
                schema_version: "0.1.0".into(),
                meta: Meta {
                    name: spec.name.clone().unwrap_or_else(|| {
                        format!("wiz-flyback-{}v-to-{}v", spec.vin as i64, spec.vout as i64)
                    }),
                    description: format!(
                        "Auto-synthesized {:.1}V -> {:.2}V @ {:.2}A Isolated Flyback (Type III)",
                        spec.vin, spec.vout, spec.iout
                    ),
                    tags: vec!["wizard".into(), "flyback".into()],
                },
                ground: "gnd".into(),
                nodes: vec![
                    "gnd".into(),
                    "vin".into(),
                    "sw".into(),
                    "sec".into(),
                    "vout".into(),
                    "vref".into(),
                ],
                signals: vec!["dctrl".into(), "ramp".into(), "gate".into()],
                parameters: params,
                elements: vec![
                    Element::Vsource {
                        id: "V1".into(),
                        p: "vin".into(),
                        n: "gnd".into(),
                        waveform: Waveform::Dc {
                            value: NumExpr::Param("$Vin".into()),
                        },
                    },
                    Element::Transformer {
                        id: "TX1".into(),
                        p1: "vin".into(),
                        n1: "sw".into(),
                        p2: "gnd".into(),
                        n2: "sec".into(),
                        n_ratio: NumExpr::Number(n_ratio),
                        lm: NumExpr::Param("$Lm".into()),
                        lk: None,
                        dcr: Some(NumExpr::Number(0.05)),
                        ic: i_m_avg,
                    },
                    Element::PwlSwitch {
                        id: "S1".into(),
                        p: "sw".into(),
                        n: "gnd".into(),
                        control: SwitchControl::Signal {
                            signal: "gate".into(),
                            vth: 0.5,
                        },
                        on: OnOff {
                            r: NumExpr::Number(0.08),
                        },
                        off: OnOff {
                            r: NumExpr::Number(1e7),
                        },
                        t_rise: Some(NumExpr::Number(20e-9)),
                        t_fall: Some(NumExpr::Number(20e-9)),
                        c_oss: Some(NumExpr::Number(100e-12)),
                    },
                    Element::Diode {
                        id: "D1".into(),
                        anode: "sec".into(),
                        cathode: "vout".into(),
                        vf: NumExpr::Number(0.45),
                        ron: NumExpr::Number(0.04),
                        roff: NumExpr::Number(1e7),
                    },
                    Element::Capacitor {
                        id: "C1".into(),
                        p: "vout".into(),
                        n: "gnd".into(),
                        c: NumExpr::Param("$C".into()),
                        esr: Some(NumExpr::Number(esr_val)),
                        esl: None,
                        ic: spec.vout,
                    },
                    Element::Resistor {
                        id: "R1".into(),
                        p: "vout".into(),
                        n: "gnd".into(),
                        r: NumExpr::Param("$Rload".into()),
                    },
                    Element::Vsource {
                        id: "VREF".into(),
                        p: "vref".into(),
                        n: "gnd".into(),
                        waveform: Waveform::Dc {
                            value: NumExpr::Number(spec.vout),
                        },
                    },
                    Element::Compensator {
                        id: "COMP1".into(),
                        comp_type: "type3".into(),
                        vref: "vref".into(),
                        vfb: "vout".into(),
                        out: "dctrl".into(),
                        f_ugf: NumExpr::Number(fc * 0.25),
                        f_z1: Some(NumExpr::Number(fc * 0.3)),
                        f_p1: Some(NumExpr::Number(fc * 4.0)),
                        f_z2: Some(NumExpr::Number(fc * 0.3)),
                        f_p2: Some(NumExpr::Number(fc * 4.0)),
                        lo: NumExpr::Number(0.05),
                        hi: NumExpr::Number(0.75),
                        ic: d,
                        r1_ref: spec.r1_ohm,
                    },
                    Element::Sawtooth {
                        id: "RAMP".into(),
                        out: "ramp".into(),
                        freq: NumExpr::Param("$Fsw".into()),
                        amp: NumExpr::Number(1.0),
                        offset: 0.0,
                        phase_deg: 0.0,
                    },
                    Element::Comparator {
                        id: "CMP1".into(),
                        inp: "dctrl".into(),
                        inn: "ramp".into(),
                        out: "gate".into(),
                        voh: 1.0,
                        vol: 0.0,
                        hyst: 0.0,
                    },
                ],
                analyses: vec![Analysis::Transient(TransientAnalysis {
                    id: "tran".into(),
                    t_start: 0.0,
                    t_end: (120.0 / fsw).min(2.5e-3),
                    h_init: 1e-9,
                    h_min: 1e-12,
                    h_max: (1.0 / (fsw * 60.0)).min(50e-9),
                    metrics_window_cycles: 4,
                    probes: vec!["v(vout)".into(), "v(sw)".into(), "s(dctrl)".into()],
                })],
                layout: BTreeMap::new(),
                regions: Vec::new(),
                wire_offsets: BTreeMap::new(),
                groups: Vec::new(),
            };
            (ir, "type3", fc)
        }
    };

    // 2. Two-stage guaranteed-convergent compensator synthesis:
    //    Stage A: Extract exact open-loop plant Gvd(jw) by driving S1 with fixed duty D -> analytical K-Factor seed
    //    Stage B: Refine on true closed-loop Floquet AC so fc & PM hit target accurately
    let d_init = match topo {
        "buck" => (spec.vout / spec.vin).clamp(0.08, 0.88),
        "boost" => (1.0 - spec.vin / spec.vout).clamp(0.12, 0.78),
        _ => 0.42,
    };
    let mut ol_ir = ir.clone();
    ol_ir.elements.retain(|e| {
        !matches!(
            e,
            Element::Compensator { .. } | Element::Comparator { .. } | Element::Sawtooth { .. }
        ) && !matches!(e, Element::Vsource { id, .. } if id == "VREF")
    });
    ol_ir.nodes.retain(|n| n != "vref");
    ol_ir.signals.clear();
    for a in &mut ol_ir.analyses {
        if let Analysis::Transient(ta) = a {
            ta.probes.retain(|p| !p.starts_with("s("));
        }
    }
    for el in &mut ol_ir.elements {
        if let Element::PwlSwitch { control, .. } = el {
            *control = SwitchControl::Clock {
                freq: NumExpr::Param("$Fsw".into()),
                duty: NumExpr::Number(d_init),
                phase_deg: 0.0,
            };
        }
    }
    let (plant_pts, _) = extract_plant_bode(&ol_ir, 10.0, (fsw * 0.45).max(50_000.0))
        .map_err(|e| format!("开环功率级频响提取失败: {e}"))?;
    let seed_comp = design_k_factor(comp_type, &plant_pts, target_fc, spec.target_pm_deg, spec.r1_ohm);
    apply_compensator_to_ir(&mut ir, &seed_comp.spec, None)?;

    // Only replace seed_comp with closed-loop refinement if the closed-loop POP actually converged cleanly
    let seed_pop_ok = Netlist::from_ir(&ir)
        .map(|n| pop_auto(&n).converged)
        .unwrap_or(false);
    let comp_res = if seed_pop_ok {
        let refined =
            design_compensator_closed_loop(&ir, comp_type, target_fc, spec.target_pm_deg, spec.r1_ohm);
        if refined.predicted_fc_hz.is_some() && refined.predicted_phase_margin_deg.is_some() {
            apply_compensator_to_ir(&mut ir, &refined.spec, None)?;
            refined
        } else {
            seed_comp
        }
    } else {
        seed_comp
    };

    // 3. Full sign-off verification: POP + AC Loop Gain + Stability + Load Step + Monte Carlo
    let net = Netlist::from_ir(&ir)?;
    let pop = pop_auto(&net);
    let ac_opt = AcOptions {
        f_start: 10.0,
        f_stop: (fsw * 0.45).max(50_000.0),
        points_per_decade: 40,
        ..Default::default()
    };
    let ac_res = sweep_loop_gain(&net, &pop, "VREF", &ac_opt);
    let stab = analyze_stability(&net, &pop, Some(("loop_gain", &ac_res)));

    let step_delta = round_eng((spec.iout * (spec.load_step_pct.clamp(5.0, 100.0) / 100.0)).max(0.05));
    let step_req = StepResponseRequest {
        step_kind: "load".into(),
        step_delta,
        pre_time_s: 40e-6,
        pulse_width_s: 350e-6,
        post_time_s: 350e-6,
        edge_time_s: 2e-6,
        settle_band_pct: 1.0,
        max_points: 1200,
    };
    let step_outcome = run_step_response(&ir, &step_req);
    let (step_res, step_err) = match step_outcome {
        Ok(r) => (Some(r), None),
        Err(e) => (None, Some(e)),
    };

    let (mc_res, mc_err) = if spec.run_monte_carlo {
        let mut tols = Vec::new();
        if ir.parameters.contains_key("L") {
            tols.push(ParamTolerance {
                param: "L".into(),
                tolerance_pct: 10.0,
                distribution: "gaussian".into(),
            });
        } else if ir.parameters.contains_key("Lm") {
            tols.push(ParamTolerance {
                param: "Lm".into(),
                tolerance_pct: 10.0,
                distribution: "gaussian".into(),
            });
        }
        if ir.parameters.contains_key("C") {
            tols.push(ParamTolerance {
                param: "C".into(),
                tolerance_pct: 10.0,
                distribution: "gaussian".into(),
            });
        }
        if ir.parameters.contains_key("Rload") {
            tols.push(ParamTolerance {
                param: "Rload".into(),
                tolerance_pct: 5.0,
                distribution: "gaussian".into(),
            });
        }
        let mc_req = MonteCarloRequest {
            tolerances: tols,
            samples: spec.mc_samples.clamp(8, 60),
            seed: 20261230,
            include_stability: true,
            source_id: None,
            specs: MonteCarloSpecs {
                vout_min: Some(spec.vout * 0.98),
                vout_max: Some(spec.vout * 1.02),
                max_ripple_pp: Some(dv_target),
                min_efficiency_pct: None,
                min_phase_margin_deg: Some(spec.target_pm_deg),
                require_stable: true,
            },
        };
        match run_monte_carlo(&ir, &mc_req) {
            Ok(r) => (Some(r), None),
            Err(e) => (None, Some(e)),
        }
    } else {
        (None, None)
    };

    // 4. Sign-off scorecard
    let vout_err_pct = ((pop.metrics.vout_avg - spec.vout).abs() / spec.vout) * 100.0;
    let ripple_pct = (pop.metrics.vout_ripple_pp / spec.vout) * 100.0;
    let mut checks = vec![
        SignoffCheck {
            id: "vout".into(),
            label: "输出稳态精度".into(),
            target: format!("{:.3} V (±1.0%)", spec.vout),
            actual: format!("{:.4} V ({:.2}%)", pop.metrics.vout_avg, vout_err_pct),
            passed: pop.converged && vout_err_pct <= 1.0,
        },
        SignoffCheck {
            id: "ripple".into(),
            label: "稳态输出纹波".into(),
            target: format!("<= {:.2}% ({})", spec.max_ripple_pct, fmt_si(dv_target, "V")),
            actual: format!("{:.2}% ({})", ripple_pct, fmt_si(pop.metrics.vout_ripple_pp, "V")),
            passed: pop.converged && pop.metrics.vout_ripple_pp <= dv_target,
        },
        SignoffCheck {
            id: "pm".into(),
            label: "环路相位裕度 PM".into(),
            target: format!(">= {:.0}°", spec.target_pm_deg),
            actual: match (ac_res.phase_margin_deg, ac_res.fc_hz) {
                (Some(pm), Some(fc)) => format!("{:.1}° @ {}", pm, fmt_si(fc, "Hz")),
                _ => "未测得".into(),
            },
            passed: ac_res
                .phase_margin_deg
                .map_or(false, |pm| pm >= spec.target_pm_deg),
        },
        SignoffCheck {
            id: "floquet".into(),
            label: "Floquet 周期稳定性".into(),
            target: "|λ|max < 1.0 & 无次谐波".into(),
            actual: format!("{} (|λ|max={:.4})", stab.overall_health, stab.max_floquet_mag),
            passed: stab.floquet_stable && !stab.subharmonic_risk,
        },
    ];
    match &step_res {
        Some(st) => {
            checks.push(SignoffCheck {
                id: "step".into(),
                label: format!("负载阶跃 (+{:.2}A) 跌落", step_delta),
                target: "<= 5.0% Vout".into(),
                actual: format!(
                    "-{:.2}% ({}) / 稳定 {}",
                    st.undershoot_pct,
                    fmt_si(st.undershoot_v, "V"),
                    st.settle_time_s
                        .map(|t| fmt_si(t, "s"))
                        .unwrap_or_else(|| "—".into())
                ),
                passed: st.converged && st.undershoot_pct <= 5.0,
            });
        }
        None => {
            checks.push(SignoffCheck {
                id: "step".into(),
                label: format!("负载阶跃 (+{:.2}A) 跌落", step_delta),
                target: "<= 5.0% Vout".into(),
                actual: format!(
                    "验证失败：{}",
                    step_err.as_deref().unwrap_or("负载阶跃未返回结果")
                ),
                passed: false,
            });
        }
    }
    if spec.run_monte_carlo {
        match &mc_res {
            Some(mc) => {
                let total = mc.samples.len();
                checks.push(SignoffCheck {
                    id: "mc".into(),
                    label: format!("蒙特卡洛公差良率 (N={total})"),
                    target: ">= 90%".into(),
                    actual: format!("{:.1}% ({}/{})", mc.yield_pct, mc.pass_count, total),
                    passed: mc.yield_pct >= 90.0,
                });
            }
            None => {
                checks.push(SignoffCheck {
                    id: "mc".into(),
                    label: "蒙特卡洛公差良率".into(),
                    target: ">= 90%".into(),
                    actual: format!("验证失败：{}", mc_err.as_deref().unwrap_or("蒙特卡洛未返回结果")),
                    passed: false,
                });
            }
        }
    }

    let all_passed = checks.iter().all(|c| c.passed);

    Ok(DesignSynthesisReport {
        topology: topo.to_string(),
        elapsed_ms: t0.elapsed().as_secs_f64() * 1e3,
        circuit: ir,
        sizing_notes: notes,
        compensator: comp_res,
        metrics: pop.metrics,
        ac: AcSummaryLite {
            mode: "loop_gain".into(),
            dc_gain_db: ac_res.dc_gain_db,
            fc_hz: ac_res.fc_hz,
            phase_margin_deg: ac_res.phase_margin_deg,
            gain_margin_db: ac_res.gain_margin_db,
        },
        stability: stab,
        step_response: step_res,
        step_error: step_err,
        monte_carlo: mc_res,
        monte_carlo_error: mc_err,
        checks,
        all_passed,
    })
}

fn build_bom(ir: &CircuitIR) -> (Vec<BomItem>, Option<RcNetworkBom>) {
    let ev = |ex: &NumExpr| eval(ex, &ir.parameters).ok();
    let mut bom = Vec::new();
    let mut rc_bom = None;

    for el in &ir.elements {
        match el {
            Element::Resistor { id, r, p, n } => bom.push(BomItem {
                id: id.clone(),
                kind: "Resistor".into(),
                value: ev(r).map(|v| fmt_si(v, "Ω")).unwrap_or_else(|| "—".into()),
                notes: format!("{p} - {n}"),
            }),
            Element::Capacitor {
                id,
                c,
                esr,
                esl,
                p,
                n,
                ..
            } => {
                let mut ns = vec![format!("{p} - {n}")];
                if let Some(v) = esr.as_ref().and_then(ev) {
                    if v > 0.0 {
                        ns.push(format!("ESR {}", fmt_si(v, "Ω")));
                    }
                }
                if let Some(v) = esl.as_ref().and_then(ev) {
                    if v > 0.0 {
                        ns.push(format!("ESL {}", fmt_si(v, "H")));
                    }
                }
                bom.push(BomItem {
                    id: id.clone(),
                    kind: "Capacitor".into(),
                    value: ev(c).map(|v| fmt_si(v, "F")).unwrap_or_else(|| "—".into()),
                    notes: ns.join(" · "),
                });
            }
            Element::Inductor {
                id,
                l,
                dcr,
                i_sat,
                p,
                n,
                ..
            } => {
                let mut ns = vec![format!("{p} - {n}")];
                if let Some(v) = dcr.as_ref().and_then(ev) {
                    if v > 0.0 {
                        ns.push(format!("DCR {}", fmt_si(v, "Ω")));
                    }
                }
                if let Some(v) = i_sat.as_ref().and_then(ev) {
                    if v > 0.0 {
                        ns.push(format!("Isat {:.2} A", v));
                    }
                }
                bom.push(BomItem {
                    id: id.clone(),
                    kind: "Inductor".into(),
                    value: ev(l).map(|v| fmt_si(v, "H")).unwrap_or_else(|| "—".into()),
                    notes: ns.join(" · "),
                });
            }
            Element::Transformer {
                id, n_ratio, lm, dcr, ..
            } => bom.push(BomItem {
                id: id.clone(),
                kind: "Transformer".into(),
                value: format!(
                    "1:{:.3} · Lm {}",
                    ev(n_ratio).unwrap_or(1.0),
                    ev(lm).map(|v| fmt_si(v, "H")).unwrap_or_default()
                ),
                notes: dcr
                    .as_ref()
                    .and_then(ev)
                    .map(|v| format!("DCR {}", fmt_si(v, "Ω")))
                    .unwrap_or_default(),
            }),
            Element::PwlSwitch {
                id,
                on,
                t_rise,
                t_fall,
                c_oss,
                ..
            } => {
                let mut ns = Vec::new();
                if let (Some(tr), Some(tf)) = (t_rise.as_ref().and_then(ev), t_fall.as_ref().and_then(ev)) {
                    ns.push(format!("tr/tf {}/{}", fmt_si(tr, "s"), fmt_si(tf, "s")));
                }
                if let Some(co) = c_oss.as_ref().and_then(ev) {
                    ns.push(format!("Coss {}", fmt_si(co, "F")));
                }
                bom.push(BomItem {
                    id: id.clone(),
                    kind: "MOSFET / Switch".into(),
                    value: format!("Ron {}", ev(&on.r).map(|v| fmt_si(v, "Ω")).unwrap_or_default()),
                    notes: ns.join(" · "),
                });
            }
            Element::Diode { id, vf, ron, .. } => bom.push(BomItem {
                id: id.clone(),
                kind: "Diode".into(),
                value: format!("Vf {:.2} V", ev(vf).unwrap_or(0.5)),
                notes: format!("Ron {}", ev(ron).map(|v| fmt_si(v, "Ω")).unwrap_or_default()),
            }),
            Element::Compensator {
                id,
                comp_type,
                f_ugf,
                f_z1,
                f_p1,
                f_z2,
                f_p2,
                r1_ref,
                ..
            } => {
                let spec = CompensatorSpec {
                    comp_type: comp_type.clone(),
                    f_ugf_hz: ev(f_ugf).unwrap_or(1000.0),
                    f_z1_hz: f_z1.as_ref().and_then(ev),
                    f_p1_hz: f_p1.as_ref().and_then(ev),
                    f_z2_hz: f_z2.as_ref().and_then(ev),
                    f_p2_hz: f_p2.as_ref().and_then(ev),
                    r1_ohm: *r1_ref,
                };
                let b = synthesize_rc_bom(&spec);
                bom.push(BomItem {
                    id: id.clone(),
                    kind: format!("Compensator ({})", comp_type.to_uppercase()),
                    value: format!("f_ugf {}", fmt_si(spec.f_ugf_hz, "Hz")),
                    notes: format!("R1={}, C1={}", fmt_si(b.r1_ohm, "Ω"), fmt_si(b.c1_f, "F")),
                });
                rc_bom = Some(b);
            }
            _ => {}
        }
    }
    (bom, rc_bom)
}

/// Generate a comprehensive Markdown + printable HTML/PDF engineering design review report
/// for any CircuitIR (optionally embedding the live schematic SVG from the frontend).
pub fn generate_design_report(
    ir: &CircuitIR,
    schematic_svg: Option<&str>,
) -> Result<DesignReportOutput, String> {
    let t0 = Instant::now();
    let title = if ir.meta.name.trim().is_empty() {
        "VeloPWL-Design".to_string()
    } else {
        ir.meta.name.clone()
    };

    let net = Netlist::from_ir(ir)?;
    let pop = pop_auto(&net);
    let fsw = net.switching_period().map(|p| 1.0 / p).unwrap_or(100_000.0);

    let has_loop = ir.elements.iter().any(|e| {
        matches!(
            e,
            Element::Compensator { .. } | Element::Comparator { .. } | Element::Sawtooth { .. }
        )
    });
    let vref_id = ir.elements.iter().find_map(|e| match e {
        Element::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => Some(id.clone()),
        _ => None,
    });
    let ac_opt = AcOptions {
        f_start: 10.0,
        f_stop: (fsw * 0.45).max(50_000.0),
        points_per_decade: 40,
        ..Default::default()
    };
    let (ac_mode, ac_res): (&str, AcResult) = if has_loop {
        if let Some(ref vr) = vref_id {
            ("loop_gain", sweep_loop_gain(&net, &pop, vr, &ac_opt))
        } else {
            ("gvd", sweep_control_to_output(&net, &pop, &ac_opt))
        }
    } else {
        ("gvd", sweep_control_to_output(&net, &pop, &ac_opt))
    };
    let stab = analyze_stability(&net, &pop, Some((ac_mode, &ac_res)));

    let est_iout = if pop.metrics.vout_avg.abs() > 0.2 {
        (pop.metrics.p_out_w / pop.metrics.vout_avg.abs()).clamp(0.1, 50.0)
    } else {
        1.0
    };
    let step_delta = round_eng((est_iout * 0.35).max(0.1));
    let (step_res, step_err) = match run_step_response(
        ir,
        &StepResponseRequest {
            step_kind: "load".into(),
            step_delta,
            pre_time_s: 40e-6,
            pulse_width_s: 300e-6,
            post_time_s: 300e-6,
            edge_time_s: 2e-6,
            settle_band_pct: 1.0,
            max_points: 1000,
        },
    ) {
        Ok(r) => (Some(r), None),
        Err(e) => (None, Some(e)),
    };

    let (bom, rc_bom) = build_bom(ir);

    let mut checks = vec![
        SignoffCheck {
            id: "pop".into(),
            label: "POP 周期稳态收敛".into(),
            target: "Converged".into(),
            actual: format!(
                "{} · {} · Vout={:.4}V",
                if pop.converged { "PASS" } else { "FAIL" },
                pop.metrics.mode,
                pop.metrics.vout_avg
            ),
            passed: pop.converged,
        },
        SignoffCheck {
            id: "stab".into(),
            label: "Floquet 稳定性与次谐波".into(),
            target: "HEALTHY".into(),
            actual: format!("{} (|λ|max={:.4})", stab.overall_health, stab.max_floquet_mag),
            passed: stab.floquet_stable && !stab.subharmonic_risk,
        },
    ];
    if ac_mode == "loop_gain" {
        checks.push(SignoffCheck {
            id: "pm".into(),
            label: "闭环相位裕度 PM".into(),
            target: ">= 45°".into(),
            actual: ac_res
                .phase_margin_deg
                .map(|pm| {
                    format!(
                        "{pm:.1}° @ {}",
                        ac_res.fc_hz.map(|f| fmt_si(f, "Hz")).unwrap_or_default()
                    )
                })
                .unwrap_or_else(|| "—".into()),
            passed: ac_res.phase_margin_deg.map_or(false, |pm| pm >= 45.0),
        });
    }
    match &step_res {
        Some(st) => {
            checks.push(SignoffCheck {
                id: "step".into(),
                label: format!("负载阶跃 (+{:.2}A)", step_delta),
                target: "跌落 <= 5%".into(),
                actual: format!("-{:.2}% ({})", st.undershoot_pct, fmt_si(st.undershoot_v, "V")),
                passed: st.converged && st.undershoot_pct <= 5.0,
            });
        }
        None => {
            checks.push(SignoffCheck {
                id: "step".into(),
                label: format!("负载阶跃 (+{:.2}A)", step_delta),
                target: "跌落 <= 5%".into(),
                actual: format!("失败：{}", step_err.as_deref().unwrap_or("未返回结果")),
                passed: false,
            });
        }
    }
    let all_passed = checks.iter().all(|c| c.passed);

    // ── Markdown Report ──
    let mut md = String::new();
    md.push_str(&format!("# VeloPWL 电源工程设计评审报告 — {title}\n\n"));
    if !ir.meta.description.trim().is_empty() {
        md.push_str(&format!("> {}\n\n", ir.meta.description));
    }
    md.push_str(&format!(
        "**综合签核结论**: {} | **开关频率**: {} | **工作模式**: {} | **效率**: {:.2}%\n\n",
        if all_passed {
            "PASS（全部达标）"
        } else {
            "REVIEW（存在待优化项）"
        },
        fmt_si(fsw, "Hz"),
        pop.metrics.mode,
        pop.metrics.efficiency_pct
    ));

    md.push_str("## 1. 签核检查清单\n\n| 检查项 | 目标规格 | 实测结果 | 状态 |\n|---|---|---|---|\n");
    for c in &checks {
        md.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            c.label,
            c.target,
            c.actual,
            if c.passed { "PASS" } else { "WARN" }
        ));
    }

    md.push_str("\n## 2. 稳态电性能与损耗分解（POP）\n\n");
    md.push_str(&format!(
        "- **输出电压均值 $V_{{\\text{{out}}}}$**: `{:.4} V`（纹波 $V_{{pp}}$: `{}`）\n",
        pop.metrics.vout_avg,
        fmt_si(pop.metrics.vout_ripple_pp, "V")
    ));
    md.push_str(&format!(
        "- **电感电流 $I_L$**: 谷值 `{:.3} A` / 峰值 `{:.3} A` / 有效值 `{:.3} A`\n",
        pop.metrics.il_valley, pop.metrics.il_peak, pop.metrics.il_rms
    ));
    md.push_str(&format!(
        "- **功率与效率**: $P_{{\\text{{in}}}} = {:.3}$ W, $P_{{\\text{{out}}}} = {:.3}$ W, 总损耗 `{:.3} W`, 效率 **`{:.2}%`**\n",
        pop.metrics.p_in_w, pop.metrics.p_out_w, pop.metrics.p_loss_w, pop.metrics.efficiency_pct
    ));
    md.push_str(&format!(
        "- **损耗明细**: 开关导通 `{}` · 开关动态/$C_{{\\text{{oss}}}}$ `{}` · 二极管 `{}` · ESR/DCR/其他 `{}`\n",
        fmt_si(pop.metrics.loss_breakdown.switch_cond_w, "W"),
        fmt_si(pop.metrics.loss_breakdown.switch_sw_w, "W"),
        fmt_si(pop.metrics.loss_breakdown.diode_cond_w, "W"),
        fmt_si(pop.metrics.loss_breakdown.resistor_other_w, "W"),
    ));

    md.push_str("\n## 3. 频域稳定性与大信号阶跃\n\n");
    md.push_str(&format!(
        "- **AC 扫频模式 (`{}`)**: DC 增益 `{:.2} dB` · 穿越频率 $f_c$ `{}` · 相位裕度 PM `{}` · 增益裕度 GM `{}`\n",
        ac_mode,
        ac_res.dc_gain_db,
        ac_res.fc_hz.map(|f| fmt_si(f, "Hz")).unwrap_or_else(|| "—".into()),
        ac_res.phase_margin_deg.map(|v| format!("{v:.1}°")).unwrap_or_else(|| "—".into()),
        ac_res.gain_margin_db.map(|v| format!("{v:.1} dB")).unwrap_or_else(|| "—".into()),
    ));
    md.push_str(&format!(
        "- **Floquet 特征值**: $|\\lambda|_{{\\max}} = {:.4}` · 阻尼比 $\\zeta = {}` · 次谐波风险 `{}`\n",
        stab.max_floquet_mag,
        stab.dominant_damping_ratio
            .map(|z| format!("{z:.3}"))
            .unwrap_or_else(|| "—".into()),
        if stab.subharmonic_risk { "是" } else { "否" }
    ));
    if let Some(ref st) = step_res {
        md.push_str(&format!(
            "- **负载阶跃 (+{:.2}A)**: 下冲 `{}` (`-{:.2}%`) · 恢复过冲 `{}` · 峰值电感电流 `{:.2} A` · 稳定时间 `{}`\n",
            st.step_delta,
            fmt_si(st.undershoot_v, "V"),
            st.undershoot_pct,
            fmt_si(st.recovery_overshoot_v, "V"),
            st.il_peak_a,
            st.settle_time_s.map(|t| fmt_si(t, "s")).unwrap_or_else(|| "—".into())
        ));
    }

    if let Some(ref rb) = rc_bom {
        md.push_str(&format!(
            "\n## 4. 运放 RC 补偿网络 BOM ({})\n\n| 元件 | 数值 |\n|---|---|\n",
            rb.comp_type.to_uppercase()
        ));
        md.push_str(&format!("| R1 | {} |\n", fmt_si(rb.r1_ohm, "Ω")));
        if let Some(r2) = rb.r2_ohm {
            md.push_str(&format!("| R2 | {} |\n", fmt_si(r2, "Ω")));
        }
        if let Some(r3) = rb.r3_ohm {
            md.push_str(&format!("| R3 | {} |\n", fmt_si(r3, "Ω")));
        }
        md.push_str(&format!("| C1 | {} |\n", fmt_si(rb.c1_f, "F")));
        if let Some(c2) = rb.c2_f {
            md.push_str(&format!("| C2 | {} |\n", fmt_si(c2, "F")));
        }
        if let Some(c3) = rb.c3_f {
            md.push_str(&format!("| C3 | {} |\n", fmt_si(c3, "F")));
        }
    }

    md.push_str(
        "\n## 5. 主回路器件 BOM 清单\n\n| 位号 | 类型 | 主参数 | 备注 / 寄生参数 |\n|---|---|---|---|\n",
    );
    for item in &bom {
        md.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            item.id, item.kind, item.value, item.notes
        ));
    }

    // ── Print-ready Self-Contained HTML/PDF Report ──
    let checks_html: String = checks
        .iter()
        .map(|c| {
            format!(
                "<tr><td>{}</td><td>{}</td><td><code>{}</code></td><td><span class='badge {}'>{}</span></td></tr>",
                c.label,
                c.target,
                c.actual,
                if c.passed { "pass" } else { "warn" },
                if c.passed { "PASS" } else { "WARN" }
            )
        })
        .collect();

    let bom_html: String = bom
        .iter()
        .map(|b| {
            format!(
                "<tr><td><b>{}</b></td><td>{}</td><td><code>{}</code></td><td>{}</td></tr>",
                b.id, b.kind, b.value, b.notes
            )
        })
        .collect();

    let rc_html = if let Some(ref rb) = rc_bom {
        let mut rows = format!(
            "<tr><td>R1</td><td><code>{}</code></td></tr>",
            fmt_si(rb.r1_ohm, "Ω")
        );
        if let Some(r2) = rb.r2_ohm {
            rows.push_str(&format!(
                "<tr><td>R2</td><td><code>{}</code></td></tr>",
                fmt_si(r2, "Ω")
            ));
        }
        if let Some(r3) = rb.r3_ohm {
            rows.push_str(&format!(
                "<tr><td>R3</td><td><code>{}</code></td></tr>",
                fmt_si(r3, "Ω")
            ));
        }
        rows.push_str(&format!(
            "<tr><td>C1</td><td><code>{}</code></td></tr>",
            fmt_si(rb.c1_f, "F")
        ));
        if let Some(c2) = rb.c2_f {
            rows.push_str(&format!(
                "<tr><td>C2</td><td><code>{}</code></td></tr>",
                fmt_si(c2, "F")
            ));
        }
        if let Some(c3) = rb.c3_f {
            rows.push_str(&format!(
                "<tr><td>C3</td><td><code>{}</code></td></tr>",
                fmt_si(c3, "F")
            ));
        }
        format!(
            "<h2>运放 RC 补偿网络 BOM ({})</h2><table><thead><tr><th>元件</th><th>计算值</th></tr></thead><tbody>{rows}</tbody></table>",
            rb.comp_type.to_uppercase()
        )
    } else {
        String::new()
    };

    let svg_block = schematic_svg
        .filter(|s| s.trim_start().starts_with("<svg"))
        .map(|s| format!("<h2>原理图快照</h2><div class='svg-box'>{s}</div>"))
        .unwrap_or_default();

    let html = format!(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<title>VeloPWL 工程设计报告 — {title}</title>
<style>
  body {{ font-family: -apple-system, BlinkMacSystemFont, "Segoe UI", "PingFang SC", sans-serif; color: #0f172a; max-width: 960px; margin: 24px auto; padding: 0 20px; line-height: 1.55; }}
  header {{ display: flex; justify-content: space-between; align-items: baseline; border-bottom: 2px solid #0284c7; padding-bottom: 10px; margin-bottom: 18px; }}
  h1 {{ font-size: 20px; margin: 0; }}
  h2 {{ font-size: 15px; margin: 22px 0 8px; border-left: 3px solid #0284c7; padding-left: 8px; }}
  .kpi-grid {{ display: grid; grid-template-columns: repeat(4, 1fr); gap: 10px; margin: 12px 0; }}
  .kpi {{ border: 1px solid #cbd5e1; border-radius: 8px; padding: 10px 12px; background: #f8fafc; }}
  .kpi .k {{ font-size: 11px; color: #64748b; }}
  .kpi .v {{ font-size: 16px; font-weight: 700; font-family: ui-monospace, monospace; margin-top: 2px; }}
  table {{ width: 100%; border-collapse: collapse; font-size: 12.5px; margin-bottom: 12px; }}
  th, td {{ border: 1px solid #cbd5e1; padding: 6px 10px; text-align: left; }}
  th {{ background: #f1f5f9; }}
  .badge {{ display: inline-block; padding: 1px 8px; border-radius: 999px; font-size: 11px; font-weight: 700; }}
  .badge.pass {{ background: #dcfce7; color: #166534; }}
  .badge.warn {{ background: #fee2e2; color: #991b1b; }}
  .svg-box {{ border: 1px solid #cbd5e1; border-radius: 8px; padding: 12px; background: #ffffff; overflow: hidden; }}
  .svg-box svg {{ width: 100%; height: auto; max-height: 360px; }}
  @media print {{ .no-print {{ display: none; }} body {{ margin: 0; }} }}
</style>
</head>
<body>
<header>
  <div><h1>VeloPWL 电源工程设计评审报告 · {title}</h1><div style="font-size:12px;color:#64748b">由 VeloPWL PWL 求解器自动生成（可直接 Ctrl+P 打印或另存 PDF）</div></div>
  <button class="no-print" onclick="window.print()" style="padding:6px 14px;border-radius:6px;border:1px solid #0284c7;background:#0284c7;color:#fff;cursor:pointer;">打印 / 导出 PDF</button>
</header>
<div class="kpi-grid">
  <div class="kpi"><div class="k">稳态输出 Vout / 模式</div><div class="v">{:.4} V · {}</div></div>
  <div class="kpi"><div class="k">输出纹波 Vpp</div><div class="v">{}</div></div>
  <div class="kpi"><div class="k">整机效率 η</div><div class="v">{:.2}% ({:.2}W)</div></div>
  <div class="kpi"><div class="k">稳定性 / PM</div><div class="v">{} · {}</div></div>
</div>
{svg_block}
<h2>签核检查清单</h2>
<table><thead><tr><th>检查项</th><th>目标规格</th><th>实测结果</th><th>状态</th></tr></thead><tbody>{checks_html}</tbody></table>
{rc_html}
<h2>主回路器件 BOM</h2>
<table><thead><tr><th>位号</th><th>类型</th><th>主参数</th><th>备注 / 寄生</th></tr></thead><tbody>{bom_html}</tbody></table>
</body>
</html>"#,
        pop.metrics.vout_avg,
        pop.metrics.mode,
        fmt_si(pop.metrics.vout_ripple_pp, "V"),
        pop.metrics.efficiency_pct,
        pop.metrics.p_out_w,
        stab.overall_health,
        ac_res
            .phase_margin_deg
            .map(|pm| format!("{pm:.1}°"))
            .unwrap_or_else(|| "—".into())
    );

    Ok(DesignReportOutput {
        title,
        elapsed_ms: t0.elapsed().as_secs_f64() * 1e3,
        markdown: md,
        html,
        bom,
        rc_bom,
        checks,
        all_passed,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn synthesize_buck_24v_to_5v_passes_signoff() {
        let spec = DesignSpec {
            topology: "auto".into(),
            vin: 24.0,
            vout: 5.0,
            iout: 2.0,
            fsw_hz: 200_000.0,
            max_ripple_pct: 1.0,
            target_pm_deg: 55.0,
            target_fc_hz: None,
            load_step_pct: 50.0,
            r1_ohm: 10_000.0,
            run_monte_carlo: true,
            mc_samples: 12,
            preferred_series: None,
            name: Some("test-wiz-buck".into()),
        };
        let rep = synthesize_converter(&spec).expect("synthesize buck");
        assert_eq!(rep.topology, "buck");
        assert!(
            (rep.metrics.vout_avg - 5.0).abs() < 0.05,
            "vout={}",
            rep.metrics.vout_avg
        );
        assert!(
            rep.stability.floquet_stable,
            "must be Floquet stable: max_mag={} ac={:?} comp={:?} vout={}",
            rep.stability.max_floquet_mag, rep.ac, rep.compensator.spec, rep.metrics.vout_avg
        );
        assert!(
            rep.ac.phase_margin_deg.unwrap_or(0.0) > 45.0,
            "PM={:?}",
            rep.ac.phase_margin_deg
        );
        let doc = generate_design_report(&rep.circuit, None).expect("report");
        assert!(doc.markdown.contains("VeloPWL 电源工程设计评审报告"));
        assert!(doc.html.contains("<!doctype html>"));
    }

    #[test]
    fn synthesize_buck_12v_to_5v_2a_200khz_25pct_step_converges_and_reports_honestly() {
        let spec = DesignSpec {
            topology: "buck".into(),
            vin: 12.0,
            vout: 5.0,
            iout: 2.0,
            fsw_hz: 200_000.0,
            max_ripple_pct: 1.0,
            target_pm_deg: 55.0,
            target_fc_hz: None,
            load_step_pct: 25.0,
            r1_ohm: 10_000.0,
            run_monte_carlo: false,
            mc_samples: 8,
            preferred_series: None,
            name: Some("test-12v-5v-2a-step".into()),
        };
        let rep = synthesize_converter(&spec).expect("synthesize 12V->5V 2A buck");
        let step_check = rep
            .checks
            .iter()
            .find(|c| c.id == "step")
            .expect("step check MUST always be present");
        assert!(
            rep.step_response.is_some(),
            "step_response must converge (step_error={:?})",
            rep.step_error
        );
        assert!(step_check.passed, "step check failed: {:?}", step_check);
        assert!(rep.step_error.is_none());
        assert_eq!(rep.all_passed, rep.checks.iter().all(|c| c.passed));

        let dv_target = (spec.vout * (spec.max_ripple_pct / 100.0)).max(2e-3);
        let ripple = rep
            .checks
            .iter()
            .find(|c| c.id == "ripple")
            .expect("ripple check");
        assert!(
            ripple.target.contains(&format!("{:.2}%", spec.max_ripple_pct)),
            "ripple target must quote the user spec, got {}",
            ripple.target
        );
        assert_eq!(
            ripple.passed,
            rep.metrics.vout_ripple_pp <= dv_target,
            "ripple pass must use the original dv_target, not a 1.15x relaxation: actual={} target={}",
            rep.metrics.vout_ripple_pp,
            dv_target
        );
        let pm = rep.checks.iter().find(|c| c.id == "pm").expect("pm check");
        assert!(
            pm.target.contains(&format!("{:.0}", spec.target_pm_deg)),
            "PM target must quote the user spec, got {}",
            pm.target
        );
        assert_eq!(
            pm.passed,
            rep.ac.phase_margin_deg.map_or(false, |v| v >= spec.target_pm_deg),
            "PM pass must use the original target_pm_deg, not target-8°: {:?}",
            rep.ac.phase_margin_deg
        );
        assert_eq!(rep.all_passed, rep.checks.iter().all(|c| c.passed));
    }
}

#[test]
fn preferred_storage_values_cross_decades() {
    assert!((preferred(99e-9, "E24") - 100e-9).abs() < 1e-16);
    assert!((preferred(46.5e-6, "E96") - 46.4e-6).abs() < 1e-16);
}
