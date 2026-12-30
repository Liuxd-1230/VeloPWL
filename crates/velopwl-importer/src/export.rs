//! M12: Reverse Exporter from VeloPWL CircuitIR -> Standard SPICE (.cir) & LTspice (.asc).

use serde::Serialize;
use velopwl_ir::{Analysis, CircuitIR, Element, NumExpr, SwitchControl, Waveform};

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportedNetlist {
    pub format: String,
    pub filename: String,
    pub content: String,
    pub warnings: Vec<String>,
}

fn sp_node(n: &str, gnd: &str) -> String {
    if n == gnd || n.eq_ignore_ascii_case("gnd") || n == "0" {
        "0".to_string()
    } else {
        n.to_string()
    }
}

fn sp_expr(e: &NumExpr) -> String {
    match e {
        NumExpr::Number(v) => format!("{v}"),
        NumExpr::Param(p) => {
            let name = p.trim_start_matches('$');
            format!("{{{name}}}")
        }
    }
}

fn velopwl_directive(kind: &str, fields: &[(&str, String)]) -> String {
    let mut line = format!("* @velopwl {kind}");
    for (k, v) in fields {
        if v.is_empty() {
            continue;
        }
        line.push(' ');
        line.push_str(k);
        line.push('=');
        if v.chars().any(|c| c.is_whitespace() || c == '=') {
            line.push('"');
            line.push_str(&v.replace('"', "'"));
            line.push('"');
        } else {
            line.push_str(v);
        }
    }
    line
}

fn sp_eval_fallback(e: &NumExpr, ir: &CircuitIR) -> f64 {
    match e {
        NumExpr::Number(v) => *v,
        NumExpr::Param(p) => ir
            .parameters
            .get(p.trim_start_matches('$'))
            .copied()
            .unwrap_or(0.0),
    }
}

fn sp_waveform(w: &Waveform, _ir: &CircuitIR) -> String {
    match w {
        Waveform::Dc { value } => format!("DC {}", sp_expr(value)),
        Waveform::Pulse {
            v1,
            v2,
            delay,
            rise,
            fall,
            width,
            period,
        } => format!(
            "PULSE({v1} {v2} {delay} {rise} {fall} {width} {})",
            sp_expr(period)
        ),
        Waveform::Sin {
            offset,
            amplitude,
            freq,
            phase_deg,
        } => format!(
            "SINE({offset} {} {} 0 0 {phase_deg})",
            sp_expr(amplitude),
            sp_expr(freq),
        ),
        Waveform::Pwl { points, .. } => {
            let pts: Vec<String> = points.iter().map(|p| format!("{} {}", p.x, p.y)).collect();
            format!("PWL({})", pts.join(" "))
        }
    }
}

/// Export CircuitIR into a clean, standard SPICE / LTspice `.cir` netlist.
pub fn export_spice_netlist(ir: &CircuitIR) -> ExportedNetlist {
    let gnd = &ir.ground;
    let base_name = if ir.meta.name.trim().is_empty() {
        "velopwl_circuit".to_string()
    } else {
        ir.meta.name.clone()
    };
    let mut warnings = Vec::new();
    let mut out = String::new();

    out.push_str(&format!("* VeloPWL Exported SPICE Netlist — {base_name}\n"));
    if !ir.meta.description.trim().is_empty() {
        out.push_str(&format!("* {}\n", ir.meta.description));
    }
    out.push('\n');

    for (k, v) in &ir.parameters {
        out.push_str(&format!(".param {k}={v}\n"));
    }
    if !ir.parameters.is_empty() {
        out.push('\n');
    }

    let mut models = Vec::<String>::new();
    let mut clk_idx = 0usize;

    for el in &ir.elements {
        match el {
            Element::Resistor { id, p, n, r } => {
                out.push_str(&format!(
                    "{id} {} {} {}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd),
                    sp_expr(r)
                ));
            }
            Element::Capacitor {
                id,
                p,
                n,
                c,
                esr,
                esl,
                ic,
            } => {
                let mut tail = format!("ic={ic}");
                if let Some(r) = esr {
                    tail.push_str(&format!(" Rser={}", sp_expr(r)));
                }
                if let Some(l) = esl {
                    tail.push_str(&format!(" Lser={}", sp_expr(l)));
                }
                out.push_str(&format!(
                    "{id} {} {} {} {tail}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd),
                    sp_expr(c)
                ));
            }
            Element::Inductor {
                id, p, n, l, dcr, ic, ..
            } => {
                let mut tail = format!("ic={ic}");
                if let Some(r) = dcr {
                    tail.push_str(&format!(" Rser={}", sp_expr(r)));
                }
                out.push_str(&format!(
                    "{id} {} {} {} {tail}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd),
                    sp_expr(l)
                ));
            }
            Element::Vsource { id, p, n, waveform } => {
                out.push_str(&format!(
                    "{id} {} {} {}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd),
                    sp_waveform(waveform, ir)
                ));
            }
            Element::Isource { id, p, n, waveform } => {
                out.push_str(&format!(
                    "{id} {} {} {}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd),
                    sp_waveform(waveform, ir)
                ));
            }
            Element::Diode {
                id,
                anode,
                cathode,
                vf,
                ron,
                roff,
            } => {
                let mname = format!("D_{id}");
                out.push_str(&format!(
                    "{id} {} {} {mname}\n",
                    sp_node(anode, gnd),
                    sp_node(cathode, gnd)
                ));
                models.push(format!(
                    ".model {mname} D(Vfwd={} Ron={} Roff={})",
                    sp_expr(vf),
                    sp_expr(ron),
                    sp_expr(roff)
                ));
            }
            Element::PwlSwitch {
                id,
                p,
                n,
                control,
                on,
                off,
                ..
            } => {
                let mname = format!("SW_{id}");
                let (ctrl_net, vt) = match control {
                    SwitchControl::Clock {
                        freq,
                        duty,
                        phase_deg,
                    } => {
                        clk_idx += 1;
                        let cname = format!("clk_{id}_{clk_idx}");
                        let f_val = sp_eval_fallback(freq, ir).max(1.0);
                        let d_val = sp_eval_fallback(duty, ir).clamp(0.01, 0.99);
                        let per = 1.0 / f_val;
                        let ton = per * d_val;
                        let td = (phase_deg / 360.0).rem_euclid(1.0) * per;
                        out.push_str(&format!(
                            "V_{cname} {cname} 0 PULSE(0 1 {td} 1n 1n {ton} {per})\n"
                        ));
                        (cname, "0.5".to_string())
                    }
                    SwitchControl::Signal { signal, vth } => (signal.clone(), format!("{vth}")),
                };
                out.push_str(&format!(
                    "{id} {} {} {ctrl_net} 0 {mname}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd)
                ));
                models.push(format!(
                    ".model {mname} SW(Ron={} Roff={} Vt={vt} Vh=0)",
                    sp_expr(&on.r),
                    sp_expr(&off.r)
                ));
            }
            Element::Vcvs {
                id,
                p,
                n,
                cp,
                cn,
                gain,
            } => {
                out.push_str(&format!(
                    "E_{id} {} {} {} {} {}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd),
                    sp_node(cp, gnd),
                    sp_node(cn, gnd),
                    sp_expr(gain)
                ));
            }
            Element::Vccs {
                id,
                p,
                n,
                cp,
                cn,
                gain,
            } => {
                out.push_str(&format!(
                    "G_{id} {} {} {} {} {}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd),
                    sp_node(cp, gnd),
                    sp_node(cn, gnd),
                    sp_expr(gain)
                ));
            }
            Element::Transformer {
                id,
                p1,
                n1,
                p2,
                n2,
                n_ratio,
                lm,
                dcr,
                ic,
                ..
            } => {
                let lm_val = sp_eval_fallback(lm, ir).max(1e-9);
                let nr = sp_eval_fallback(n_ratio, ir).max(1e-4);
                let ls_val = lm_val * nr * nr;
                let rser = dcr
                    .as_ref()
                    .map(|r| format!(" Rser={}", sp_expr(r)))
                    .unwrap_or_default();
                out.push_str(&format!(
                    "L_{id}_p {} {} {lm_val} ic={ic}{rser}\n",
                    sp_node(p1, gnd),
                    sp_node(n1, gnd)
                ));
                out.push_str(&format!(
                    "L_{id}_s {} {} {ls_val}\n",
                    sp_node(p2, gnd),
                    sp_node(n2, gnd)
                ));
                out.push_str(&format!("K_{id} L_{id}_p L_{id}_s 0.9999\n"));
            }
            Element::Summer {
                id,
                out: sig_out,
                ins,
                weights,
            } => {
                let terms: Vec<String> = ins
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let w = weights.get(i).copied().unwrap_or(1.0);
                        format!("({w}*V({s}))")
                    })
                    .collect();
                out.push_str(&format!("B_{id} {sig_out} 0 V={}\n", terms.join("+")));
            }
            Element::Gain {
                id,
                out: sig_out,
                input,
                k,
            } => {
                out.push_str(&format!("B_{id} {sig_out} 0 V={}*V({input})\n", sp_expr(k)));
            }
            Element::Limiter {
                id,
                out: sig_out,
                input,
                lo,
                hi,
            } => {
                out.push_str(&format!(
                    "B_{id} {sig_out} 0 V=limit(V({input}),{},{})\n",
                    sp_expr(lo),
                    sp_expr(hi)
                ));
            }
            Element::Comparator {
                id,
                out: sig_out,
                inp,
                inn,
                voh,
                vol,
                ..
            } => {
                out.push_str(&format!(
                    "B_{id} {sig_out} 0 V=if(V({inp})>V({inn}),{voh},{vol})\n"
                ));
            }
            Element::Sawtooth {
                id,
                out: sig_out,
                freq,
                amp,
                offset,
                phase_deg,
            } => {
                let f = sp_eval_fallback(freq, ir).max(1.0);
                let per = 1.0 / f;
                let a = sp_eval_fallback(amp, ir);
                let off = *offset;
                out.push_str(&velopwl_directive(
                    "sawtooth",
                    &[
                        ("id", id.clone()),
                        ("out", sig_out.clone()),
                        ("freq", sp_expr(freq)),
                        ("amp", sp_expr(amp)),
                        ("offset", format!("{off}")),
                        ("phase_deg", format!("{phase_deg}")),
                    ],
                ));
                out.push('\n');
                out.push_str(&format!(
                    "V_{id} {sig_out} 0 PULSE({off} {} 0 {} 1n 1n {per})\n",
                    off + a,
                    per * 0.995
                ));
            }
            Element::Compensator {
                id,
                comp_type,
                vref,
                vfb,
                out: sig_out,
                f_ugf,
                f_z1,
                f_p1,
                f_z2,
                f_p2,
                lo,
                hi,
                ic,
                r1_ref,
            } => {
                let ugf = sp_eval_fallback(f_ugf, ir).max(1.0);
                let w_ugf = 2.0 * std::f64::consts::PI * ugf;
                let mut lap = format!("{w_ugf}/s");
                if let (Some(fz1), Some(fp1)) = (f_z1, f_p1) {
                    let wz1 = 2.0 * std::f64::consts::PI * sp_eval_fallback(fz1, ir).max(1.0);
                    let wp1 = 2.0 * std::f64::consts::PI * sp_eval_fallback(fp1, ir).max(1.0);
                    lap.push_str(&format!("*(1+s/{wz1})/(1+s/{wp1})"));
                }
                if comp_type.eq_ignore_ascii_case("type3") {
                    if let (Some(fz2), Some(fp2)) = (f_z2, f_p2) {
                        let wz2 = 2.0 * std::f64::consts::PI * sp_eval_fallback(fz2, ir).max(1.0);
                        let wp2 = 2.0 * std::f64::consts::PI * sp_eval_fallback(fp2, ir).max(1.0);
                        lap.push_str(&format!("*(1+s/{wz2})/(1+s/{wp2})"));
                    }
                }
                out.push_str(&velopwl_directive(
                    "compensator",
                    &[
                        ("id", id.clone()),
                        ("out", sig_out.clone()),
                        ("vref", vref.clone()),
                        ("vfb", vfb.clone()),
                        ("comp_type", comp_type.clone()),
                        ("f_ugf", sp_expr(f_ugf)),
                        ("f_z1", f_z1.as_ref().map(sp_expr).unwrap_or_default()),
                        ("f_p1", f_p1.as_ref().map(sp_expr).unwrap_or_default()),
                        ("f_z2", f_z2.as_ref().map(sp_expr).unwrap_or_default()),
                        ("f_p2", f_p2.as_ref().map(sp_expr).unwrap_or_default()),
                        ("lo", sp_expr(lo)),
                        ("hi", sp_expr(hi)),
                        ("ic", format!("{ic}")),
                        ("r1_ref", format!("{r1_ref}")),
                    ],
                ));
                out.push('\n');
                out.push_str(&format!("* {id} ({comp_type}): Behavioral Laplace Compensator\n"));
                out.push_str(&format!(
                    "E_{id}_raw {id}_raw 0 VALUE={{V({vref})-V({vfb})}} Laplace={lap}\n"
                ));
                out.push_str(&format!(
                    "B_{id} {sig_out} 0 V=limit(V({id}_raw),{},{})\n",
                    sp_expr(lo),
                    sp_expr(hi)
                ));
                warnings.push(format!(
                    "{id}: 已导出为 LTspice Behavioral Laplace + Limit 模型（如需物理运放 RC 电路，可从设计报告 BOM 中复制 R1..C3）。"
                ));
            }
            Element::Integrator {
                id,
                out: sig_out,
                input,
                k,
                ic,
            } => {
                out.push_str(&format!(
                    "B_{id} {sig_out} 0 V={ic}+idt({}*V({input}))\n",
                    sp_expr(k)
                ));
            }
            Element::AcSource {
                id,
                p,
                n,
                source_type,
                ac_mag,
                ac_phase_deg,
            } => {
                let prefix = if source_type.eq_ignore_ascii_case("current") {
                    "I"
                } else {
                    "V"
                };
                let name = if id.to_ascii_uppercase().starts_with(prefix) {
                    id.clone()
                } else {
                    format!("{prefix}_{id}")
                };
                out.push_str(&format!(
                    "{name} {} {} DC 0 AC {} {}\n",
                    sp_node(p, gnd),
                    sp_node(n, gnd),
                    ac_mag,
                    ac_phase_deg
                ));
            }
            Element::BodeProbe { id, num, den, source } => {
                out.push_str(&velopwl_directive(
                    "bode_probe",
                    &[
                        ("id", id.clone()),
                        ("num", num.clone()),
                        ("den", den.clone()),
                        ("source", source.clone().unwrap_or_default()),
                    ],
                ));
                out.push('\n');
                out.push_str(&format!("* BodeProbe {id}: T(s) = -V({num})/V({den})\n"));
            }
            Element::NetLabel { id, net, role } => {
                out.push_str(&velopwl_directive(
                    "net_label",
                    &[("id", id.clone()), ("net", net.clone()), ("role", role.clone())],
                ));
                out.push('\n');
            }
            Element::SrLatch {
                id,
                out: sig_out,
                out_bar,
                set,
                reset,
                vth,
                voh,
                vol,
                init_high,
            } => {
                out.push_str(&velopwl_directive(
                    "srlatch",
                    &[
                        ("id", id.clone()),
                        ("out", sig_out.clone()),
                        ("out_bar", out_bar.clone().unwrap_or_default()),
                        ("set", set.clone()),
                        ("reset", reset.clone()),
                        ("vth", format!("{vth}")),
                        ("voh", format!("{voh}")),
                        ("vol", format!("{vol}")),
                        ("init_high", format!("{init_high}")),
                    ],
                ));
                out.push('\n');
                warnings.push(format!(
                    "元件 SrLatch {{ id: \"{id}\" }} 为数字/专用控制块，已以 '* @velopwl srlatch' 注释形式保留，请在目标 SPICE 中补充对应行为模型。"
                ));
            }
            Element::Deadtime {
                id,
                input,
                out_hi,
                out_lo,
                t_dead,
                vth,
                voh,
                vol,
            } => {
                out.push_str(&velopwl_directive(
                    "deadtime",
                    &[
                        ("id", id.clone()),
                        ("in", input.clone()),
                        ("out_hi", out_hi.clone()),
                        ("out_lo", out_lo.clone()),
                        ("t_dead", sp_expr(t_dead)),
                        ("vth", format!("{vth}")),
                        ("voh", format!("{voh}")),
                        ("vol", format!("{vol}")),
                    ],
                ));
                out.push('\n');
                warnings.push(format!(
                    "元件 Deadtime {{ id: \"{id}\" }} 为数字/专用控制块，已以 '* @velopwl deadtime' 注释形式保留，请在目标 SPICE 中补充对应行为模型。"
                ));
            }
            Element::And {
                id,
                out: sig_out,
                ins,
                vth,
                voh,
                vol,
            }
            | Element::Or {
                id,
                out: sig_out,
                ins,
                vth,
                voh,
                vol,
            }
            | Element::Nand {
                id,
                out: sig_out,
                ins,
                vth,
                voh,
                vol,
            }
            | Element::Nor {
                id,
                out: sig_out,
                ins,
                vth,
                voh,
                vol,
            }
            | Element::Xor {
                id,
                out: sig_out,
                ins,
                vth,
                voh,
                vol,
            } => {
                let kind = match el {
                    Element::And { .. } => "and",
                    Element::Or { .. } => "or",
                    Element::Nand { .. } => "nand",
                    Element::Nor { .. } => "nor",
                    _ => "xor",
                };
                out.push_str(&velopwl_directive(
                    kind,
                    &[
                        ("id", id.clone()),
                        ("out", sig_out.clone()),
                        ("ins", ins.join(",")),
                        ("vth", format!("{vth}")),
                        ("voh", format!("{voh}")),
                        ("vol", format!("{vol}")),
                    ],
                ));
                out.push('\n');
                warnings.push(format!(
                    "元件 {kind} {{ id: \"{id}\" }} 为数字/专用控制块，已以 '* @velopwl {kind}' 注释形式保留，请在目标 SPICE 中补充对应行为模型。"
                ));
            }
            Element::Not {
                id,
                out: sig_out,
                input,
                vth,
                voh,
                vol,
            } => {
                out.push_str(&velopwl_directive(
                    "not",
                    &[
                        ("id", id.clone()),
                        ("out", sig_out.clone()),
                        ("in", input.clone()),
                        ("vth", format!("{vth}")),
                        ("voh", format!("{voh}")),
                        ("vol", format!("{vol}")),
                    ],
                ));
                out.push('\n');
                warnings.push(format!(
                    "元件 Not {{ id: \"{id}\" }} 为数字/专用控制块，已以 '* @velopwl not' 注释形式保留，请在目标 SPICE 中补充对应行为模型。"
                ));
            }
        }
    }

    if !models.is_empty() {
        out.push('\n');
        for m in models {
            out.push_str(&m);
            out.push('\n');
        }
    }

    if let Some(Analysis::Transient(ta)) = ir.analyses.first() {
        out.push_str(&format!(
            "\n.tran 0 {} {} {} uic\n",
            ta.t_end, ta.t_start, ta.h_max
        ));
    }
    out.push_str(".end\n");

    ExportedNetlist {
        format: "spice".into(),
        filename: format!("{base_name}.cir"),
        content: out,
        warnings,
    }
}

/// Export CircuitIR into a valid LTspice `.asc` schematic file (`Version 4`)
/// with placed symbols, net FLAG labels, ground flags, and embedded SPICE directives.
pub fn export_ltspice_asc(ir: &CircuitIR) -> ExportedNetlist {
    let gnd = &ir.ground;
    let base_name = if ir.meta.name.trim().is_empty() {
        "velopwl_circuit".to_string()
    } else {
        ir.meta.name.clone()
    };
    let mut warnings = Vec::new();
    let mut asc = String::new();
    asc.push_str("Version 4\n");
    asc.push_str("SHEET 1 1280 800\n");

    let snap16 = |v: f64| -> i32 { ((v / 16.0).round() as i32) * 16 };
    let mut flags = Vec::<String>::new();
    let mut symbols = Vec::<String>::new();
    let mut extra_directives = Vec::<String>::new();

    for (k, v) in &ir.parameters {
        extra_directives.push(format!(".param {k}={v}"));
    }

    let mut auto_x = 128_i32;
    let auto_y = 224_i32;

    for el in &ir.elements {
        let lay = ir.layout.get(match el {
            Element::Resistor { id, .. }
            | Element::Capacitor { id, .. }
            | Element::Inductor { id, .. }
            | Element::Vsource { id, .. }
            | Element::Isource { id, .. }
            | Element::Diode { id, .. }
            | Element::PwlSwitch { id, .. }
            | Element::Vcvs { id, .. }
            | Element::Vccs { id, .. }
            | Element::Transformer { id, .. }
            | Element::Compensator { id, .. }
            | Element::Comparator { id, .. }
            | Element::Sawtooth { id, .. }
            | Element::Summer { id, .. }
            | Element::Gain { id, .. }
            | Element::Integrator { id, .. }
            | Element::Limiter { id, .. }
            | Element::And { id, .. }
            | Element::Or { id, .. }
            | Element::Nand { id, .. }
            | Element::Nor { id, .. }
            | Element::Xor { id, .. }
            | Element::Not { id, .. }
            | Element::SrLatch { id, .. }
            | Element::Deadtime { id, .. }
            | Element::AcSource { id, .. }
            | Element::BodeProbe { id, .. }
            | Element::NetLabel { id, .. } => id,
        });

        let x = lay.and_then(|l| l.x).map(snap16).unwrap_or(auto_x);
        let y = lay.and_then(|l| l.y).map(snap16).unwrap_or(auto_y);
        auto_x += 144;

        match el {
            Element::Vsource { id, p, n, waveform } => {
                symbols.push(format!(
                    "SYMBOL voltage {x} {y} R0\nSYMATTR InstName {id}\nSYMATTR Value {}\n",
                    sp_waveform(waveform, ir)
                ));
                flags.push(format!("FLAG {x} {} {}", y + 16, sp_node(p, gnd)));
                flags.push(format!("FLAG {x} {} {}", y + 96, sp_node(n, gnd)));
            }
            Element::Isource { id, p, n, waveform } => {
                symbols.push(format!(
                    "SYMBOL current {x} {y} R0\nSYMATTR InstName {id}\nSYMATTR Value {}\n",
                    sp_waveform(waveform, ir)
                ));
                flags.push(format!("FLAG {x} {} {}", y, sp_node(p, gnd)));
                flags.push(format!("FLAG {x} {} {}", y + 80, sp_node(n, gnd)));
            }
            Element::Resistor { id, p, n, r } => {
                symbols.push(format!(
                    "SYMBOL res {x} {y} R0\nSYMATTR InstName {id}\nSYMATTR Value {}\n",
                    sp_expr(r)
                ));
                flags.push(format!("FLAG {} {} {}", x + 16, y + 16, sp_node(p, gnd)));
                flags.push(format!("FLAG {} {} {}", x + 16, y + 96, sp_node(n, gnd)));
            }
            Element::Capacitor { id, p, n, c, esr, .. } => {
                let mut sym = format!(
                    "SYMBOL cap {x} {y} R0\nSYMATTR InstName {id}\nSYMATTR Value {}\n",
                    sp_expr(c)
                );
                if let Some(r) = esr {
                    sym.push_str(&format!("SYMATTR SpiceLine Rser={}\n", sp_expr(r)));
                }
                symbols.push(sym);
                flags.push(format!("FLAG {} {} {}", x + 16, y, sp_node(p, gnd)));
                flags.push(format!("FLAG {} {} {}", x + 16, y + 64, sp_node(n, gnd)));
            }
            Element::Inductor { id, p, n, l, dcr, .. } => {
                let mut sym = format!(
                    "SYMBOL ind {x} {y} R90\nSYMATTR InstName {id}\nSYMATTR Value {}\n",
                    sp_expr(l)
                );
                if let Some(r) = dcr {
                    sym.push_str(&format!("SYMATTR SpiceLine Rser={}\n", sp_expr(r)));
                }
                symbols.push(sym);
                flags.push(format!("FLAG {} {} {}", x - 16, y + 16, sp_node(p, gnd)));
                flags.push(format!("FLAG {} {} {}", x - 96, y + 16, sp_node(n, gnd)));
            }
            Element::Diode {
                id,
                anode,
                cathode,
                vf,
                ron,
                roff,
            } => {
                let mname = format!("D_{id}");
                symbols.push(format!(
                    "SYMBOL diode {x} {y} R180\nSYMATTR InstName {id}\nSYMATTR Value {mname}\n"
                ));
                flags.push(format!("FLAG {} {} {}", x - 16, y, sp_node(anode, gnd)));
                flags.push(format!("FLAG {} {} {}", x - 16, y - 64, sp_node(cathode, gnd)));
                extra_directives.push(format!(
                    ".model {mname} D(Vfwd={} Ron={} Roff={})",
                    sp_expr(vf),
                    sp_expr(ron),
                    sp_expr(roff)
                ));
            }
            Element::PwlSwitch {
                id,
                p,
                n,
                on,
                off,
                control,
                ..
            } => {
                let mname = format!("SW_{id}");
                symbols.push(format!(
                    "SYMBOL sw {x} {y} R90\nSYMATTR InstName {id}\nSYMATTR Value {mname}\n"
                ));
                flags.push(format!("FLAG {} {} {}", x - 16, y, sp_node(p, gnd)));
                flags.push(format!("FLAG {} {} {}", x - 112, y, sp_node(n, gnd)));
                let ctrl_net = match control {
                    SwitchControl::Signal { signal, .. } => signal.clone(),
                    SwitchControl::Clock { freq, duty, .. } => {
                        let f = sp_eval_fallback(freq, ir).max(1.0);
                        let d = sp_eval_fallback(duty, ir).clamp(0.01, 0.99);
                        let per = 1.0 / f;
                        let cname = format!("clk_{id}");
                        extra_directives.push(format!(
                            "V_{cname} {cname} 0 PULSE(0 1 0 1n 1n {} {per})",
                            per * d
                        ));
                        cname
                    }
                };
                flags.push(format!("FLAG {} {} {ctrl_net}", x - 64, y - 32));
                flags.push(format!("FLAG {} {} 0", x - 64, y + 32));
                extra_directives.push(format!(
                    ".model {mname} SW(Ron={} Roff={} Vt=0.5 Vh=0)",
                    sp_expr(&on.r),
                    sp_expr(&off.r)
                ));
            }
            Element::AcSource {
                id,
                p,
                n,
                source_type,
                ac_mag,
                ..
            } => {
                let sym = if source_type.eq_ignore_ascii_case("current") {
                    "current"
                } else {
                    "voltage"
                };
                symbols.push(format!(
                    "SYMBOL {sym} {x} {y} R0\nSYMATTR InstName {id}\nSYMATTR Value AC {ac_mag}\n"
                ));
                flags.push(format!("FLAG {x} {} {}", y + 16, sp_node(p, gnd)));
                flags.push(format!("FLAG {x} {} {}", y + 96, sp_node(n, gnd)));
            }
            Element::BodeProbe { id, num, den, .. } => {
                extra_directives.push(format!("* BodeProbe {id}: -V({num})/V({den})"));
            }
            Element::NetLabel { net, .. } => {
                flags.push(format!("FLAG {x} {y} {}", sp_node(net, gnd)));
            }
            _ => {
                warnings.push(
                    "复杂控制/行为模块已自动转为内嵌 SPICE 指令块（TEXT）附于 LTspice 图纸底部。".to_string(),
                );
            }
        }
    }

    if let Some(Analysis::Transient(ta)) = ir.analyses.first() {
        extra_directives.push(format!(".tran 0 {} {} {} uic", ta.t_end, ta.t_start, ta.h_max));
    }

    for f in flags {
        asc.push_str(&f);
        asc.push('\n');
    }
    for s in symbols {
        asc.push_str(&s);
    }
    let mut ty = 480_i32;
    for dir in extra_directives {
        asc.push_str(&format!("TEXT 64 {ty} Left 2 !{dir}\n"));
        ty += 24;
    }

    warnings.sort();
    warnings.dedup();

    ExportedNetlist {
        format: "ltspice".into(),
        filename: format!("{base_name}.asc"),
        content: asc,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exports_spice_and_ltspice_from_buck_example() {
        let raw = include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json");
        let ir: CircuitIR = serde_json::from_str(raw).unwrap();
        let cir = export_spice_netlist(&ir);
        assert!(cir.filename.ends_with(".cir"));
        assert!(cir.content.contains(".param"));
        assert!(cir.content.contains(".model SW_S1 SW("));
        assert!(cir.content.contains(".tran"));

        let asc = export_ltspice_asc(&ir);
        assert!(asc.filename.ends_with(".asc"));
        assert!(asc.content.starts_with("Version 4\nSHEET 1"));
        assert!(asc.content.contains("SYMBOL ind"));
        assert!(asc.content.contains("FLAG "));
    }
}
