//! Collision-free LTspice `.asc` export with real symbol pin geometry and orthogonal wires.

use crate::export::ExportedNetlist;
use crate::schematic_geom::{
    connect_pins, is_ground_net, ltspice_orient, transform_bbox, transform_pin, BBox, Placer, Pt, WireSeg,
};
use std::collections::{BTreeMap, BTreeSet};
use velopwl_ir::{Analysis, CircuitIR, Element, NumExpr, SwitchControl, Waveform};

const GRID: i32 = 16;

fn sp_node(n: &str, gnd: &str) -> String {
    if is_ground_net(n, gnd) {
        "0".to_string()
    } else {
        n.to_string()
    }
}

fn sense(name: &str, gnd: &str) -> String {
    let s = name.trim();
    if s.ends_with(')') && (s.starts_with("i(") || s.starts_with("I(")) {
        return format!("I{}", &s[1..]);
    }
    format!("V({})", sp_node(s, gnd))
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

fn sp_eval(e: &NumExpr, ir: &CircuitIR) -> f64 {
    match e {
        NumExpr::Number(v) => *v,
        NumExpr::Param(p) => ir
            .parameters
            .get(p.trim_start_matches('$'))
            .copied()
            .unwrap_or(0.0),
    }
}

fn sp_waveform(w: &Waveform) -> String {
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

fn element_id(el: &Element) -> &str {
    match el {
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
    }
}

#[derive(Clone, Copy)]
struct LocalPin {
    order: usize,
    x: i32,
    y: i32,
}

struct SymbolGeom {
    pins: &'static [LocalPin],
    keep: BBox,
}

fn geom(sym: &str) -> SymbolGeom {
    match sym {
        "Digital\\srflop" => SymbolGeom {
            pins: &[
                LocalPin { order: 1, x: -48, y: 48 },
                LocalPin { order: 2, x: -48, y: 96 },
                LocalPin { order: 6, x: 64, y: 96 },
                LocalPin { order: 7, x: 48, y: 48 },
                LocalPin { order: 8, x: -48, y: 128 },
            ],
            keep: BBox::from_corners(-48, 16, 64, 128),
        },
        "res" | "ind" => SymbolGeom {
            pins: &[
                LocalPin {
                    order: 1,
                    x: 16,
                    y: 16,
                },
                LocalPin {
                    order: 2,
                    x: 16,
                    y: 96,
                },
            ],
            keep: BBox::from_corners(0, 16, 32, 96),
        },
        "cap" | "diode" => SymbolGeom {
            pins: &[
                LocalPin {
                    order: 1,
                    x: 16,
                    y: 0,
                },
                LocalPin {
                    order: 2,
                    x: 16,
                    y: 64,
                },
            ],
            keep: BBox::from_corners(0, 0, 32, 64),
        },
        "voltage" | "bv" => SymbolGeom {
            pins: &[
                LocalPin {
                    order: 1,
                    x: 0,
                    y: 16,
                },
                LocalPin {
                    order: 2,
                    x: 0,
                    y: 96,
                },
            ],
            keep: BBox::from_corners(-32, 16, 32, 96),
        },
        "current" => SymbolGeom {
            pins: &[
                LocalPin { order: 1, x: 0, y: 0 },
                LocalPin {
                    order: 2,
                    x: 0,
                    y: 80,
                },
            ],
            keep: BBox::from_corners(-32, 0, 32, 80),
        },
        "sw" => SymbolGeom {
            pins: &[
                LocalPin {
                    order: 1,
                    x: 0,
                    y: 16,
                },
                LocalPin {
                    order: 2,
                    x: 0,
                    y: 96,
                },
                LocalPin {
                    order: 3,
                    x: -48,
                    y: 80,
                },
                LocalPin {
                    order: 4,
                    x: -48,
                    y: 32,
                },
            ],
            keep: BBox::from_corners(-48, 16, 32, 96),
        },
        "e" => SymbolGeom {
            pins: &[
                LocalPin {
                    order: 1,
                    x: 0,
                    y: 16,
                },
                LocalPin {
                    order: 2,
                    x: 0,
                    y: 96,
                },
                LocalPin {
                    order: 3,
                    x: -48,
                    y: 32,
                },
                LocalPin {
                    order: 4,
                    x: -48,
                    y: 80,
                },
            ],
            keep: BBox::from_corners(-48, 16, 32, 96),
        },
        "g" => SymbolGeom {
            pins: &[
                LocalPin {
                    order: 1,
                    x: 0,
                    y: 96,
                },
                LocalPin {
                    order: 2,
                    x: 0,
                    y: 16,
                },
                LocalPin {
                    order: 3,
                    x: -48,
                    y: 32,
                },
                LocalPin {
                    order: 4,
                    x: -48,
                    y: 80,
                },
            ],
            keep: BBox::from_corners(-48, 16, 32, 96),
        },
        _ => SymbolGeom {
            pins: &[
                LocalPin {
                    order: 1,
                    x: 0,
                    y: 16,
                },
                LocalPin {
                    order: 2,
                    x: 0,
                    y: 96,
                },
            ],
            keep: BBox::from_corners(-32, 16, 32, 96),
        },
    }
}

struct Inst {
    symbol: String,
    x: i32,
    y: i32,
    orient: String,
    inst_name: String,
    value: String,
    spice_line: Option<String>,
    pin_nets: Vec<(usize, String)>,
}

struct PinSite {
    pt: Pt,
    net: String,
}

fn emit_symbol(inst: &Inst) -> String {
    let mut s = format!(
        "SYMBOL {} {} {} {}\nSYMATTR InstName {}\nSYMATTR Value {}\n",
        inst.symbol, inst.x, inst.y, inst.orient, inst.inst_name, inst.value
    );
    if let Some(line) = &inst.spice_line {
        s.push_str(&format!("SYMATTR SpiceLine {line}\n"));
    }
    s
}

fn world_pins(inst: &Inst) -> Vec<(usize, Pt)> {
    let g = geom(&inst.symbol);
    g.pins
        .iter()
        .map(|p| (p.order, transform_pin(inst.x, inst.y, &inst.orient, p.x, p.y)))
        .collect()
}

fn world_keep(inst: &Inst) -> BBox {
    transform_bbox(inst.x, inst.y, &inst.orient, geom(&inst.symbol).keep)
}

/// Export CircuitIR into a valid LTspice `.asc` schematic (`Version 4`).
pub fn export_ltspice_asc(ir: &CircuitIR) -> ExportedNetlist {
    let gnd = ir.ground.as_str();
    let base_name = if ir.meta.name.trim().is_empty() {
        "velopwl_circuit".to_string()
    } else {
        ir.meta.name.clone()
    };
    let mut warnings = Vec::new();
    let mut extra_directives = Vec::<String>::new();
    for (k, v) in &ir.parameters {
        extra_directives.push(format!(".param {k}={v}"));
    }

    let mut placer = Placer::new(GRID, 128, 160, 2400, 64);
    let mut insts: Vec<Inst> = Vec::new();

    let place_inst = |placer: &mut Placer,
                      symbol: &str,
                      orient: String,
                      inst_name: String,
                      value: String,
                      spice_line: Option<String>,
                      pin_nets: Vec<(usize, String)>|
     -> Inst {
        let (x, y, _) = placer.place(geom(symbol).keep, &orient);
        Inst {
            symbol: symbol.to_string(),
            x,
            y,
            orient,
            inst_name,
            value,
            spice_line,
            pin_nets,
        }
    };

    for el in &ir.elements {
        let id = element_id(el);
        let orient = ltspice_orient(ir.layout.get(id));
        match el {
            Element::Vsource { id, p, n, waveform } => {
                insts.push(place_inst(
                    &mut placer,
                    "voltage",
                    orient,
                    id.clone(),
                    sp_waveform(waveform),
                    None,
                    vec![(1, sp_node(p, gnd)), (2, sp_node(n, gnd))],
                ));
            }
            Element::Isource { id, p, n, waveform } => {
                insts.push(place_inst(
                    &mut placer,
                    "current",
                    orient,
                    id.clone(),
                    sp_waveform(waveform),
                    None,
                    vec![(1, sp_node(p, gnd)), (2, sp_node(n, gnd))],
                ));
            }
            Element::Resistor { id, p, n, r } => {
                insts.push(place_inst(
                    &mut placer,
                    "res",
                    orient,
                    id.clone(),
                    sp_expr(r),
                    None,
                    vec![(1, sp_node(p, gnd)), (2, sp_node(n, gnd))],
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
                ..
            } => {
                let mut spice = Vec::new();
                if *ic != 0.0 {
                    spice.push(format!("IC={ic}"));
                }
                if let Some(r) = esr {
                    spice.push(format!("Rser={}", sp_expr(r)));
                }
                if let Some(l) = esl {
                    spice.push(format!("Lser={}", sp_expr(l)));
                }
                insts.push(place_inst(
                    &mut placer,
                    "cap",
                    orient,
                    id.clone(),
                    sp_expr(c),
                    if spice.is_empty() {
                        None
                    } else {
                        Some(spice.join(" "))
                    },
                    vec![(1, sp_node(p, gnd)), (2, sp_node(n, gnd))],
                ));
            }
            Element::Inductor { id, p, n, l, dcr, ic, .. } => {
                insts.push(place_inst(
                    &mut placer,
                    "ind",
                    orient,
                    id.clone(),
                    sp_expr(l),
                    match dcr {
                        Some(r) => Some(format!("Rser={} IC={ic}", sp_expr(r))),
                        None if *ic != 0.0 => Some(format!("IC={ic}")),
                        None => None,
                    },
                    vec![(1, sp_node(p, gnd)), (2, sp_node(n, gnd))],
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
                insts.push(place_inst(
                    &mut placer,
                    "diode",
                    orient,
                    id.clone(),
                    mname.clone(),
                    None,
                    vec![(1, sp_node(anode, gnd)), (2, sp_node(cathode, gnd))],
                ));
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
                control,
                on,
                off,
                ..
            } => {
                let mname = format!("SW_{id}");
                let (ctrl_net, vt) = match control {
                    SwitchControl::Signal { signal, vth } => (sp_node(signal, gnd), format!("{vth}")),
                    SwitchControl::Clock {
                        freq,
                        duty,
                        phase_deg,
                    } => {
                        let f = sp_eval(freq, ir).max(1.0);
                        let d = sp_eval(duty, ir).clamp(0.01, 0.99);
                        let per = 1.0 / f;
                        let td = (phase_deg / 360.0).rem_euclid(1.0) * per;
                        let cname = format!("clk_{id}");
                        insts.push(place_inst(
                            &mut placer,
                            "voltage",
                            "R0".into(),
                            format!("VCLK_{id}"),
                            format!("PULSE(0 1 {td} 1n 1n {} {per})", per * d),
                            None,
                            vec![(1, cname.clone()), (2, "0".into())],
                        ));
                        (cname, "0.5".to_string())
                    }
                };
                insts.push(place_inst(
                    &mut placer,
                    "sw",
                    orient,
                    id.clone(),
                    mname.clone(),
                    None,
                    vec![
                        (1, sp_node(p, gnd)),
                        (2, sp_node(n, gnd)),
                        (3, ctrl_net),
                        (4, "0".into()),
                    ],
                ));
                extra_directives.push(format!(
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
                insts.push(place_inst(
                    &mut placer,
                    "e",
                    orient,
                    format!("E_{id}"),
                    sp_expr(gain),
                    None,
                    vec![
                        (1, sp_node(p, gnd)),
                        (2, sp_node(n, gnd)),
                        (3, sp_node(cp, gnd)),
                        (4, sp_node(cn, gnd)),
                    ],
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
                insts.push(place_inst(
                    &mut placer,
                    "g",
                    orient,
                    format!("G_{id}"),
                    sp_expr(gain),
                    None,
                    vec![
                        (1, sp_node(p, gnd)),
                        (2, sp_node(n, gnd)),
                        (3, sp_node(cp, gnd)),
                        (4, sp_node(cn, gnd)),
                    ],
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
                let sym = if source_type.eq_ignore_ascii_case("current") {
                    "current"
                } else {
                    "voltage"
                };
                insts.push(place_inst(
                    &mut placer,
                    sym,
                    orient,
                    id.clone(),
                    format!("DC 0 AC {ac_mag} {ac_phase_deg}"),
                    None,
                    vec![(1, sp_node(p, gnd)), (2, sp_node(n, gnd))],
                ));
            }
            Element::Sawtooth {
                id,
                out,
                freq,
                amp,
                offset,
                ..
            } => {
                let f = sp_eval(freq, ir).max(1.0);
                let per = 1.0 / f;
                let a = sp_eval(amp, ir);
                insts.push(place_inst(
                    &mut placer,
                    "voltage",
                    orient,
                    format!("V_{id}"),
                    format!("PULSE({offset} {} 0 {} 1n 1n {per})", offset + a, per * 0.995),
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Gain { id, out, input, k } => {
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    format!("V={}*{}", sp_expr(k), sense(input, gnd)),
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Limiter {
                id,
                out,
                input,
                lo,
                hi,
            } => {
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    format!(
                        "V=limit(V({}),{},{})",
                        sp_node(input, gnd),
                        sp_expr(lo),
                        sp_expr(hi)
                    ),
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Integrator {
                id,
                out,
                input,
                k,
                ic,
            } => {
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    format!("V={ic}+idt({}*{})", sp_expr(k), sense(input, gnd)),
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Summer {
                id,
                out,
                ins,
                weights,
            } => {
                let terms: Vec<String> = ins
                    .iter()
                    .enumerate()
                    .map(|(i, s)| {
                        let w = weights.get(i).copied().unwrap_or(1.0);
                        format!("({w}*{})", sense(s, gnd))
                    })
                    .collect();
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    format!("V={}", terms.join("+")),
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Comparator {
                id,
                out,
                inp,
                inn,
                voh,
                vol,
                ..
            } => {
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    format!(
                        "V=if({}>{},{voh},{vol})",
                        sense(inp, gnd),
                        sense(inn, gnd)
                    ),
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Compensator {
                id, vref, vfb, out, lo, hi, comp_type, f_ugf, f_z1, f_p1, f_z2, f_p2, ic, ..
            } => {
                // Match the transient solver's integrator followed by zero/pole sections.
                // Capacitor voltages hold the state, including the initial DC bias.
                let mut state = format!("__vpwl_{id}_x0");
                let error = format!("({}-{})", sense(vref, gnd), sense(vfb, gnd));
                let (lo, hi) = (sp_expr(lo), sp_expr(hi));
                let span = format!("max(abs({hi}-{lo}),1)/2");
                let drive = format!("2*pi*{}*{error}", sp_expr(f_ugf));
                extra_directives.push(format!("C_{id}_x0 {state} 0 1 IC={ic}"));
                extra_directives.push(format!(
                    "B_{id}_int 0 {state} I=if(V({state})>{hi}+{span},min({drive},0),if(V({state})<{lo}-{span},max({drive},0),{drive}))"
                ));
                let stages = match comp_type.as_str() { "type1" => 0, "type3" => 2, _ => 1 };
                for (i, (z, p, default_z, default_p)) in [
                    (f_z1, f_p1, "1000", "20000"), (f_z2, f_p2, "1500", "40000"),
                ].into_iter().take(stages).enumerate() {
                    let z = z.as_ref().map(sp_expr).unwrap_or_else(|| default_z.into());
                    let p = p.as_ref().map(sp_expr).unwrap_or_else(|| default_p.into());
                    let lp = format!("__vpwl_{id}_lp{i}");
                    let next = format!("__vpwl_{id}_y{i}");
                    extra_directives.push(format!("C_{id}_lp{i} {lp} 0 1 IC={ic}"));
                    extra_directives.push(format!("B_{id}_lp{i} 0 {lp} I=2*pi*{p}*(V({state})-V({lp}))"));
                    extra_directives.push(format!("B_{id}_y{i} {next} 0 V=V({lp})+({p}/{z})*(V({state})-V({lp}))"));
                    state = next;
                }
                insts.push(place_inst(
                    &mut placer, "bv", orient, format!("B_{id}"),
                    format!("V=limit(V({state}),{lo},{hi})"), None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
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
                ..
            } => {
                let lm_val = sp_eval(lm, ir).max(1e-9);
                let nr = sp_eval(n_ratio, ir).max(1e-4);
                let ls_val = lm_val * nr * nr;
                insts.push(place_inst(
                    &mut placer,
                    "ind",
                    orient.clone(),
                    format!("L_{id}_p"),
                    format!("{lm_val}"),
                    dcr.as_ref().map(|r| format!("Rser={}", sp_expr(r))),
                    vec![(1, sp_node(p1, gnd)), (2, sp_node(n1, gnd))],
                ));
                insts.push(place_inst(
                    &mut placer,
                    "ind",
                    orient,
                    format!("L_{id}_s"),
                    format!("{ls_val}"),
                    None,
                    vec![(1, sp_node(p2, gnd)), (2, sp_node(n2, gnd))],
                ));
                extra_directives.push(format!("K_{id} L_{id}_p L_{id}_s 0.9999"));
                warnings.push(format!(
                    "{id}: 变压器已展开为耦合电感 L_{id}_p / L_{id}_s，引脚按 LTspice ind 几何连接。"
                ));
            }
            Element::SrLatch { id, out, out_bar, set, reset, voh, vol, vth, min_off_time, .. } => {
                let mut pins = vec![(1, sp_node(set, gnd)), (2, sp_node(reset, gnd)),
                    (7, sp_node(out, gnd)), (8, "0".into())];
                if let Some(bar) = out_bar {
                    pins.push((6, sp_node(bar, gnd)));
                } else {
                    pins.push((6, format!("__vpwl_{id}_nq")));
                }
                insts.push(place_inst(
                    &mut placer, "Digital\\srflop", orient, format!("A_{id}"),
                    format!("Vhigh={voh} Vlow={vol} Ref={vth} Td=1n Trise=1n Tfall=1n"), None, pins,
                ));
                if *min_off_time > 0.0 {
                    warnings.push(format!("{id}: LTspice SRFLOP 未实现最小关断时间 {min_off_time} s。"));
                }
            }
            Element::Deadtime { id, input, out_hi, out_lo, voh, vol, t_dead, vth } => {
                let v = sense(input, gnd);
                let delay = sp_expr(t_dead);
                for (suffix, op, output) in [("HI", ">", out_hi), ("LO", "<", out_lo)] {
                    insts.push(place_inst(
                        &mut placer, "bv", orient.clone(), format!("B_{id}_{suffix}"),
                        format!("V=if(({v}{op}{vth}) & (delay({v},{delay}){op}{vth}),{voh},{vol})"),
                        None, vec![(1, sp_node(output, gnd)), (2, "0".into())],
                    ));
                }
            }
            Element::And {
                id,
                out,
                ins,
                voh,
                vol,
                ..
            }
            | Element::Nand {
                id,
                out,
                ins,
                voh,
                vol,
                ..
            } => {
                let pred = ins
                    .iter()
                    .map(|s| format!("V({})>0.5", sp_node(s, gnd)))
                    .collect::<Vec<_>>()
                    .join(" & ");
                let expr = if matches!(el, Element::Nand { .. }) {
                    format!("V=if({pred},{vol},{voh})")
                } else {
                    format!("V=if({pred},{voh},{vol})")
                };
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    expr,
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Or {
                id,
                out,
                ins,
                voh,
                vol,
                ..
            }
            | Element::Nor {
                id,
                out,
                ins,
                voh,
                vol,
                ..
            } => {
                let pred = ins
                    .iter()
                    .map(|s| format!("V({})>0.5", sp_node(s, gnd)))
                    .collect::<Vec<_>>()
                    .join(" | ");
                let expr = if matches!(el, Element::Nor { .. }) {
                    format!("V=if({pred},{vol},{voh})")
                } else {
                    format!("V=if({pred},{voh},{vol})")
                };
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    expr,
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Xor {
                id,
                out,
                ins,
                voh,
                vol,
                ..
            } => {
                let a = ins.first().map(|s| sp_node(s, gnd)).unwrap_or_else(|| "0".into());
                let b = ins.get(1).map(|s| sp_node(s, gnd)).unwrap_or_else(|| "0".into());
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    format!("V=if((V({a})>0.5)!=(V({b})>0.5),{voh},{vol})"),
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::Not {
                id,
                out,
                input,
                voh,
                vol,
                ..
            } => {
                insts.push(place_inst(
                    &mut placer,
                    "bv",
                    orient,
                    format!("B_{id}"),
                    format!("V=if(V({})>0.5,{vol},{voh})", sp_node(input, gnd)),
                    None,
                    vec![(1, sp_node(out, gnd)), (2, "0".into())],
                ));
            }
            Element::BodeProbe { id, num, den, .. } => {
                extra_directives.push(format!("* BodeProbe {id}: -V({num})/V({den})"));
            }
            Element::NetLabel { net, .. } => {
                extra_directives.push(format!("* NetLabel {}", sp_node(net, gnd)));
            }
        }
    }

    if let Some(Analysis::Transient(ta)) = ir.analyses.first() {
        extra_directives.push(format!(".tran 0 {} {} {} uic", ta.t_end, ta.t_start, ta.h_max));
    }

    let mut pin_sites: Vec<PinSite> = Vec::new();
    let mut obstacles: Vec<BBox> = Vec::new();
    for inst in &insts {
        obstacles.push(world_keep(inst).inflate(8));
        let pins = world_pins(inst);
        for (order, pt) in pins {
            if let Some((_, net)) = inst.pin_nets.iter().find(|(o, _)| *o == order) {
                pin_sites.push(PinSite { pt, net: net.clone() });
            }
        }
    }

    let mut nets: BTreeMap<String, Vec<Pt>> = BTreeMap::new();
    for site in &pin_sites {
        nets.entry(site.net.clone()).or_default().push(site.pt);
    }

    let sites: Vec<_> = pin_sites.iter().map(|s| (s.pt, s.net.clone())).collect();
    let mut wires: Vec<(WireSeg, String)> = Vec::new();
    let mut flags: Vec<(Pt, String)> = Vec::new();
    let high_fanout = 4usize;
    // LTspice splits a wire at intermediate SRFLOP pins. Use local labels
    // for these nets so a route cannot cross the complementary output.
    let latch_nets: BTreeSet<_> = insts.iter()
        .filter(|i| i.symbol == "Digital\\srflop")
        .flat_map(|i| i.pin_nets.iter().map(|(_, net)| net.as_str()))
        .collect();

    for (net, pins) in &nets {
        let mut uniq = pins.clone();
        uniq.sort_by_key(|p| (p.x, p.y));
        uniq.dedup();
        let ground = net == "0";
        if ground || latch_nets.contains(net.as_str()) || uniq.len() >= high_fanout {
            for p in &uniq {
                flags.push((*p, net.clone()));
            }
        } else {
            if let Some(p) = uniq.first() {
                flags.push((*p, net.clone()));
            }
            for pair in uniq.windows(2) {
                if let Some(path) = connect_pins(pair[0], pair[1], net, GRID, &sites, &obstacles, &wires) {
                    wires.extend(path.into_iter().map(|w| (w, net.clone())));
                } else {
                    // Give both disconnected pieces the same LTspice net label.
                    flags.extend(pair.iter().map(|p| (*p, net.clone())));
                }
            }
        }
    }

    // Guarantee every pin sits on a FLAG or WIRE endpoint / segment.
    let mut covered: BTreeSet<(i32, i32)> = BTreeSet::new();
    for (p, _) in &flags {
        covered.insert((p.x, p.y));
    }
    for (w, _) in &wires {
        covered.insert((w.x1, w.y1));
        covered.insert((w.x2, w.y2));
    }
    for site in &pin_sites {
        if !covered.contains(&(site.pt.x, site.pt.y)) {
            flags.push((site.pt, site.net.clone()));
        }
    }

    let max_x = insts
        .iter()
        .map(|i| world_keep(i).x2)
        .max()
        .unwrap_or(1280)
        .max(1280)
        + 128;
    let max_y = insts
        .iter()
        .map(|i| world_keep(i).y2)
        .max()
        .unwrap_or(800)
        .max(640)
        + 64;
    let sheet_w = ((max_x / 16) + 1) * 16;
    let sheet_h = ((max_y / 16) + 1) * 16 + (extra_directives.len() as i32 + 2) * 24;

    let mut asc = String::new();
    asc.push_str("Version 4\n");
    asc.push_str(&format!("SHEET 1 {sheet_w} {sheet_h}\n"));
    for (w, _) in &wires {
        if w.x1 == w.x2 && w.y1 == w.y2 {
            continue;
        }
        asc.push_str(&format!("WIRE {} {} {} {}\n", w.x1, w.y1, w.x2, w.y2));
    }
    let mut seen_flags = BTreeSet::new();
    for (p, net) in &flags {
        if seen_flags.insert((p.x, p.y, net.clone())) {
            asc.push_str(&format!("FLAG {} {} {net}\n", p.x, p.y));
        }
    }
    for inst in &insts {
        asc.push_str(&emit_symbol(inst));
    }
    let mut ty = max_y + 32;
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
    use crate::schematic_geom::transform_pin;

    #[test]
    fn ltspice_pin_offsets_match_standard_symbols_across_rotations() {
        let cases = [
            ("res", 16, 16),
            ("cap", 16, 0),
            ("ind", 16, 16),
            ("voltage", 0, 16),
            ("current", 0, 0),
            ("diode", 16, 0),
            ("sw", 0, 16),
            ("e", 0, 16),
            ("bv", 0, 16),
        ];
        for (sym, px, py) in cases {
            let r0 = transform_pin(100, 200, "R0", px, py);
            assert_eq!(r0, Pt::new(100 + px, 200 + py), "{sym} R0");
            let r90 = transform_pin(100, 200, "R90", px, py);
            assert_eq!(r90, Pt::new(100 - py, 200 + px), "{sym} R90");
            let r180 = transform_pin(100, 200, "R180", px, py);
            assert_eq!(r180, Pt::new(100 - px, 200 - py), "{sym} R180");
            let r270 = transform_pin(100, 200, "R270", px, py);
            assert_eq!(r270, Pt::new(100 + py, 200 - px), "{sym} R270");
        }
        // Historical exporter bugs: sw R90 pin B is y-span 96, not 112; ind R90 uses (-py, px).
        assert_eq!(transform_pin(0, 0, "R90", 0, 96), Pt::new(-96, 0));
        assert_eq!(transform_pin(0, 0, "R90", 16, 16), Pt::new(-16, 16));
        assert_eq!(transform_pin(0, 0, "R180", 16, 0), Pt::new(-16, 0));
    }
}
