//! Collision-free SIMPLIS/SIMetrix `.sxsch` export with real pin geometry and `.Wire` routing.

use crate::export::ExportedNetlist;
use crate::schematic_geom::{
    is_ground_net, route_net, simplis_orient, transform_bbox, transform_pin, BBox, Placer, Pt, WireSeg,
};
use std::collections::BTreeMap;
use velopwl_ir::{Analysis, CircuitIR, Element, NumExpr, SwitchControl, Waveform};

const GRID: i32 = 120;

fn sx_num(e: &NumExpr, ir: &CircuitIR) -> f64 {
    match e {
        NumExpr::Number(v) => *v,
        NumExpr::Param(p) => ir
            .parameters
            .get(p.trim_start_matches('$'))
            .copied()
            .unwrap_or(0.0),
    }
}

fn sx_net(n: &str, gnd: &str) -> String {
    if is_ground_net(n, gnd) {
        "0".to_string()
    } else {
        format!("#{}", n.to_ascii_uppercase())
    }
}

fn canon_net(n: &str, gnd: &str) -> String {
    if is_ground_net(n, gnd) {
        "0".to_string()
    } else {
        n.to_string()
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

fn symbol_pins(sym: &str) -> &'static [(usize, i32, i32)] {
    match sym {
        "res" => &[(1, 0, 0), (2, 0, 360)],
        "cap" => &[(1, 0, 0), (2, 0, 240)],
        "ind" => &[(1, 0, 0), (2, 480, 0)],
        "dio" => &[(1, 0, 0), (2, 0, 240)],
        "dc_source" | "vwave_v2" | "ipwl" | "ac_source" => &[(1, 0, 0), (2, 0, 480)],
        "simplis_prim_vcswitch" => &[(1, 0, 0), (2, 0, 360), (3, -240, 120), (4, -240, 240)],
        "gnd" | "term" | "modport" => &[(1, 0, 0)],
        "vcvs" | "vccs" => &[(1, 0, 0), (2, 0, 360), (3, -240, 0), (4, -240, 360)],
        "OPAMP_PARAM_V8" => &[(1, 0, 60), (2, 0, 180), (3, 180, 0), (4, 180, 240), (5, 360, 120)],
        "SIMPLIS_DIGI1_COMP_Y" => &[(1, 360, 120), (4, 0, 60), (5, 0, 180)],
        "SIMPLIS_DIGI1_SRLATCH_1_NONE_Y" => &[(1, 360, 60), (2, 360, 180), (4, 0, 60), (5, 0, 180)],
        "bode_probe2" => &[(1, 0, 0), (2, 360, 0)],
        "velopwl_transformer" => &[(1, 0, 0), (2, 0, 480), (3, 480, 0), (4, 480, 480)],
        "velopwl_summer2" | "velopwl_and2" | "velopwl_or2" | "velopwl_nand2" | "velopwl_nor2"
        | "velopwl_xor2" => &[(1, 360, 120), (2, 0, 60), (3, 0, 180)],
        "velopwl_summer3" => &[(1, 360, 120), (2, 0, 40), (3, 0, 120), (4, 0, 200)],
        "velopwl_integrator" | "velopwl_limiter" | "velopwl_gain" | "velopwl_not" => {
            &[(1, 360, 120), (2, 0, 120)]
        }
        "velopwl_deadtime" => &[(1, 0, 120), (2, 360, 60), (3, 360, 180)],
        _ => &[(1, 0, 0)],
    }
}

fn symbol_keep(sym: &str) -> BBox {
    match sym {
        "res" => BBox::from_corners(-48, 0, 48, 360),
        "cap" => BBox::from_corners(-72, 0, 72, 240),
        "ind" => BBox::from_corners(0, -72, 480, 72),
        "dio" => BBox::from_corners(-84, 0, 84, 240),
        "dc_source" | "vwave_v2" | "ipwl" | "ac_source" => BBox::from_corners(-120, 0, 120, 480),
        "simplis_prim_vcswitch" => BBox::from_corners(-240, 0, 72, 360),
        "gnd" => BBox::from_corners(-120, 0, 120, 192),
        "term" | "modport" => BBox::from_corners(0, -60, 300, 60),
        "vcvs" | "vccs" => BBox::from_corners(-240, 0, 48, 360),
        "OPAMP_PARAM_V8" => BBox::from_corners(0, 0, 360, 240),
        "SIMPLIS_DIGI1_COMP_Y" | "SIMPLIS_DIGI1_SRLATCH_1_NONE_Y" => BBox::from_corners(0, 0, 360, 240),
        "bode_probe2" => BBox::from_corners(0, -60, 360, 60),
        "velopwl_transformer" => BBox::from_corners(0, 0, 480, 480),
        "velopwl_deadtime" | "velopwl_summer2" | "velopwl_summer3" | "velopwl_and2" | "velopwl_or2"
        | "velopwl_nand2" | "velopwl_nor2" | "velopwl_xor2" | "velopwl_integrator" | "velopwl_limiter"
        | "velopwl_gain" | "velopwl_not" => BBox::from_corners(0, 0, 360, 240),
        _ => BBox::from_corners(-60, -60, 360, 360),
    }
}

struct Inst {
    symbol: String,
    x: i32,
    y: i32,
    orient: String,
    body: String,
    pin_nets: Vec<(usize, String)>,
}

fn emit_instance(inst: &Inst) -> String {
    inst.body.clone()
}

fn world_pins(inst: &Inst) -> Vec<(usize, Pt)> {
    symbol_pins(&inst.symbol)
        .iter()
        .map(|(ord, px, py)| (*ord, transform_pin(inst.x, inst.y, &inst.orient, *px, *py)))
        .collect()
}

fn world_keep(inst: &Inst) -> BBox {
    transform_bbox(inst.x, inst.y, &inst.orient, symbol_keep(&inst.symbol))
}

fn inst_block(symbol: &str, x: i32, y: i32, orient: &str, props: &str, netnames: &str) -> String {
    format!(
        ".Instance\nAttributes type=symbol name=\"{symbol}\" x={x} y={y} orient={orient}\n{props}Netnames {netnames}\n.EndInstance\n"
    )
}

pub fn export_sxsch(ir: &CircuitIR, format: &str, library: &str) -> ExportedNetlist {
    let ext = match format.trim().to_ascii_lowercase().as_str() {
        "sxcmp" | "sxsmp" => "sxcmp",
        "wxsch" => "wxsch",
        _ => "sxsch",
    };
    let base_name = if ir.meta.name.trim().is_empty() {
        "velopwl_circuit".to_string()
    } else {
        ir.meta.name.clone()
    };
    let gnd = ir.ground.as_str();
    let mut warnings = Vec::new();
    let mut out = String::new();

    out.push_str("SIMetrixFile type=schematic format=1.0 revision=8\n");
    out.push_str(".Component\n");

    if ext == "sxcmp" {
        let mut ext_ports: Vec<String> = ir
            .elements
            .iter()
            .filter_map(|e| match e {
                Element::NetLabel { net, .. } if net != gnd => Some(net.to_ascii_uppercase()),
                _ => None,
            })
            .collect();
        if ext_ports.is_empty() {
            for n in &ir.nodes {
                if n != gnd && (n == "vin" || n == "vout" || n == "vref" || n == "sw") {
                    ext_ports.push(n.to_ascii_uppercase());
                }
            }
        }
        ext_ports.sort();
        ext_ports.dedup();
        let h = ((ext_ports.len().max(2) as i32) + 1) * 360;
        out.push_str(".Symbol\n");
        out.push_str(&format!(
            "Attributes name=\"component\" description=\"{base_name}\" track=1\n"
        ));
        out.push_str("Segment x1=120 y1=120 x2=1800 y2=120\n");
        out.push_str(&format!("Segment x1=120 y1=120 x2=120 y2={h}\n"));
        out.push_str(&format!("Segment x1=1800 y1=120 x2=1800 y2={h}\n"));
        out.push_str(&format!("Segment x1=120 y1={h} x2=1800 y2={h}\n"));
        for (idx, p) in ext_ports.iter().enumerate() {
            let py = 360 + (idx as i32) * 360;
            out.push_str(&format!(
                "Pin name=\"{p}\" order={} x=0 y={py} visible=1 xlabel=180 ylabel=-36 align=LeftBase\n",
                idx + 1
            ));
        }
        out.push_str("Property name=\"MODEL\" value=\"X\" visible=0\n");
        out.push_str("Property name=\"SIMULATOR\" value=\"Simplis\" visible=0\n");
        out.push_str(&format!(
            "Property name=\"ModuleName\" value=\"{base_name}\" visible=0\n"
        ));
        out.push_str(".EndSymbol\n");
    }

    out.push_str(".Schematic\n");
    out.push_str(library);

    let mut placer = Placer::new(GRID, 600, 1200, 14400, 360);
    let mut insts: Vec<Inst> = Vec::new();
    let mut detected_fsw: Option<f64> = None;

    let place = |placer: &mut Placer, symbol: &str, orient: String| -> (i32, i32) {
        let (x, y, _) = placer.place(symbol_keep(symbol), &orient);
        (x, y)
    };
    let place_near = |placer: &mut Placer, symbol: &str, orient: &str, hx: i32, hy: i32| -> (i32, i32) {
        let (x, y, _) = placer.place_near(symbol_keep(symbol), orient, hx, hy);
        (x, y)
    };

    for el in &ir.elements {
        let id = element_id(el);
        let orient = simplis_orient(ir.layout.get(id));
        match el {
            Element::Resistor { id, p, n, r } => {
                let (x, y) = place(&mut placer, "res", orient.clone());
                let rv = sx_num(r, ir);
                insts.push(Inst {
                    symbol: "res".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "res",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"R\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{rv}\" visible=1\n"
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(p, gnd), sx_net(n, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(p, gnd)), (2, canon_net(n, gnd))],
                });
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
                let (x, y) = place(&mut placer, "cap", orient.clone());
                let cv = sx_num(c, ir);
                let val_str = if ic.abs() > 0.0 {
                    format!("{cv} IC={ic}")
                } else {
                    format!("{cv}")
                };
                let esr_prop = esr
                    .as_ref()
                    .map(|e| {
                        format!(
                            "Property name=\"VELOPWL_ESR\" value=\"{}\" visible=0\n",
                            sx_num(e, ir)
                        )
                    })
                    .unwrap_or_default();
                let esl_prop = esl
                    .as_ref()
                    .map(|e| {
                        format!(
                            "Property name=\"VELOPWL_ESL\" value=\"{}\" visible=0\n",
                            sx_num(e, ir)
                        )
                    })
                    .unwrap_or_default();
                insts.push(Inst {
                    symbol: "cap".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "cap",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"C\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{val_str}\" visible=1\n{esr_prop}{esl_prop}"
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(p, gnd), sx_net(n, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(p, gnd)), (2, canon_net(n, gnd))],
                });
            }
            Element::Inductor {
                id, p, n, l, dcr, ic, ..
            } => {
                let (x, y) = place(&mut placer, "ind", orient.clone());
                let lv = sx_num(l, ir);
                let val_str = if ic.abs() > 0.0 {
                    format!("{lv} IC={ic}")
                } else {
                    format!("{lv}")
                };
                let dcr_prop = dcr
                    .as_ref()
                    .map(|e| {
                        format!(
                            "Property name=\"VELOPWL_DCR\" value=\"{}\" visible=0\n",
                            sx_num(e, ir)
                        )
                    })
                    .unwrap_or_default();
                insts.push(Inst {
                    symbol: "ind".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "ind",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"L\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{val_str}\" visible=1\n{dcr_prop}"
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(p, gnd), sx_net(n, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(p, gnd)), (2, canon_net(n, gnd))],
                });
            }
            Element::Diode {
                id,
                anode,
                cathode,
                vf,
                ron,
                roff,
            } => {
                let (x, y) = place(&mut placer, "dio", orient.clone());
                insts.push(Inst {
                    symbol: "dio".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "dio",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"D\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"PARAM_VALUES\" value=\"USER_DIODE_FWD_VOLTAGE={} USER_DIODE_FWD_RES={} USER_DIODE_OFF_RESISTANCE={}\" visible=0\n",
                            sx_num(vf, ir),
                            sx_num(ron, ir),
                            sx_num(roff, ir)
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\"",
                            sx_net(anode, gnd),
                            sx_net(cathode, gnd)
                        ),
                    ),
                    pin_nets: vec![(1, canon_net(anode, gnd)), (2, canon_net(cathode, gnd))],
                });
            }
            Element::Vsource { id, p, n, waveform } => match waveform {
                Waveform::Dc { value } => {
                    let (x, y) = place(&mut placer, "dc_source", orient.clone());
                    let v = sx_num(value, ir);
                    insts.push(Inst {
                            symbol: "dc_source".into(),
                            x,
                            y,
                            orient: orient.clone(),
                            body: inst_block(
                                "dc_source",
                                x,
                                y,
                                &orient,
                                &format!(
                                    "Property name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{v}\" visible=1\n"
                                ),
                                &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(p, gnd), sx_net(n, gnd)),
                            ),
                            pin_nets: vec![(1, canon_net(p, gnd)), (2, canon_net(n, gnd))],
                        });
                }
                Waveform::Pulse {
                    v1,
                    v2,
                    delay,
                    rise,
                    fall,
                    width,
                    period,
                } => {
                    let (x, y) = place(&mut placer, "vwave_v2", orient.clone());
                    let per = sx_num(period, ir).max(1e-12);
                    let freq = 1.0 / per;
                    let dr_pct = ((*width / per) * 100.0).clamp(0.0, 100.0);
                    insts.push(Inst {
                            symbol: "vwave_v2".into(),
                            x,
                            y,
                            orient: orient.clone(),
                            body: inst_block(
                                "vwave_v2",
                                x,
                                y,
                                &orient,
                                &format!(
                                    "Property name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"SIMPLIS_VALUE\" value=\"_V1={v1} _V2={v2} _FREQ={freq:.6e} _DRATIOX100={dr_pct:.4} _PWIDTH={width:.6e} _DELAY={delay:.6e} _T_RISE={rise:.6e} _T_FALL={fall:.6e}\" visible=0\n"
                                ),
                                &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(p, gnd), sx_net(n, gnd)),
                            ),
                            pin_nets: vec![(1, canon_net(p, gnd)), (2, canon_net(n, gnd))],
                        });
                }
                _ => {
                    let (x, y) = place(&mut placer, "dc_source", orient.clone());
                    insts.push(Inst {
                            symbol: "dc_source".into(),
                            x,
                            y,
                            orient: orient.clone(),
                            body: inst_block(
                                "dc_source",
                                x,
                                y,
                                &orient,
                                &format!(
                                    "Property name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"0\" visible=1\n"
                                ),
                                &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(p, gnd), sx_net(n, gnd)),
                            ),
                            pin_nets: vec![(1, canon_net(p, gnd)), (2, canon_net(n, gnd))],
                        });
                    warnings.push(format!(
                        "电压源 {id} 的非 DC/Pulse 波形已回退为 0V 占位，请在 SIMPLIS 中确认波形设置。"
                    ));
                }
            },
            Element::Isource { id, p, n, waveform } => {
                let (x, y) = place(&mut placer, "ipwl", orient.clone());
                let pairs = match waveform {
                    Waveform::Dc { value } => {
                        let iv = sx_num(value, ir);
                        format!("0 {iv} 1 {iv}")
                    }
                    Waveform::Pwl { points, .. } => points
                        .iter()
                        .map(|pt| format!("{} {}", pt.x, pt.y))
                        .collect::<Vec<_>>()
                        .join(" "),
                    Waveform::Pulse {
                        v1,
                        v2,
                        delay,
                        rise,
                        fall,
                        width,
                        ..
                    } => {
                        let t1 = *delay;
                        let t2 = t1 + (*rise).max(1e-9);
                        let t3 = t2 + *width;
                        let t4 = t3 + (*fall).max(1e-9);
                        format!("0 {v1} {t1} {v1} {t2} {v2} {t3} {v2} {t4} {v1}")
                    }
                    _ => "0 0 1 0".to_string(),
                };
                insts.push(Inst {
                    symbol: "ipwl".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "ipwl",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"I\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"SPICE_PAIRS\" value=\"{pairs}\" visible=0\n"
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(p, gnd), sx_net(n, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(p, gnd)), (2, canon_net(n, gnd))],
                });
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
                let (x, y) = place(&mut placer, "simplis_prim_vcswitch", orient.clone());
                let ron = sx_num(&on.r, ir);
                let roff = sx_num(&off.r, ir);
                let (ctrl_net, vth, clock_spec) = match control {
                    SwitchControl::Signal { signal, vth } => (canon_net(signal, gnd), *vth, None),
                    SwitchControl::Clock {
                        freq,
                        duty,
                        phase_deg,
                    } => {
                        let f = sx_num(freq, ir).max(1.0);
                        let d = sx_num(duty, ir).clamp(0.0, 1.0);
                        detected_fsw.get_or_insert(f);
                        (format!("CLK_{id}"), 2.5, Some((f, d, *phase_deg)))
                    }
                };
                insts.push(Inst {
                    symbol: "simplis_prim_vcswitch".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "simplis_prim_vcswitch",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"RON\" value=\"{ron}\" visible=0\nProperty name=\"ROFF\" value=\"{roff}\" visible=0\nProperty name=\"THRESHOLD\" value=\"{vth}\" visible=0\nProperty name=\"VALUE\" value=\"ROFF={roff} RON={ron} THRESHOLD={vth} HYSTWD=10m IC='OPEN' LOGIC='POS'\" visible=0\n"
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\" pin3=\"{}\" pin4=\"0\"",
                            sx_net(p, gnd),
                            sx_net(n, gnd),
                            sx_net(&ctrl_net, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(p, gnd)),
                        (2, canon_net(n, gnd)),
                        (3, ctrl_net.clone()),
                        (4, "0".into()),
                    ],
                });
                if let Some((f, d, phase_deg)) = clock_spec {
                    let per = 1.0 / f;
                    let width = per * d;
                    let delay = ((phase_deg / 360.0).rem_euclid(1.0)) * per;
                    let dr_pct = d * 100.0;
                    let (cx, cy) = place_near(&mut placer, "vwave_v2", "N0", x - 720, y + 600);
                    insts.push(Inst {
                        symbol: "vwave_v2".into(),
                        x: cx,
                        y: cy,
                        orient: "N0".into(),
                        body: inst_block(
                            "vwave_v2",
                            cx,
                            cy,
                            "N0",
                            &format!(
                                "Property name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"VCLK_{id}\" visible=1\nProperty name=\"SIMPLIS_VALUE\" value=\"_V1=0 _V2=5 _FREQ={f:.6e} _DRATIOX100={dr_pct:.4} _PWIDTH={width:.6e} _DELAY={delay:.6e} _T_RISE=10n _T_FALL=10n\" visible=0\nProperty name=\"VELOPWL_CLK\" value=\"{id}|{f:.12e}|{d:.12e}|{phase_deg:.12e}\" visible=0\n"
                            ),
                            &format!("pin1=\"{}\" pin2=\"0\"", sx_net(&ctrl_net, gnd)),
                        ),
                        pin_nets: vec![(1, ctrl_net), (2, "0".into())],
                    });
                }
            }
            Element::Sawtooth {
                id,
                out,
                freq,
                amp,
                offset,
                phase_deg,
            } => {
                let (x, y) = place(&mut placer, "vwave_v2", orient.clone());
                let f = sx_num(freq, ir).max(1.0);
                detected_fsw.get_or_insert(f);
                let per = 1.0 / f;
                let a = sx_num(amp, ir);
                let v1 = *offset;
                let v2 = *offset + a;
                let rise = per * 0.98;
                let fall = per * 0.02;
                let delay = ((phase_deg / 360.0).rem_euclid(1.0)) * per;
                insts.push(Inst {
                    symbol: "vwave_v2".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "vwave_v2",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"V\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"SIMPLIS_VALUE\" value=\"_V1={v1} _V2={v2} _FREQ={f:.6e} _DRATIOX100=0.01 _PWIDTH=1e-12 _DELAY={delay:.6e} _T_RISE={rise:.6e} _T_FALL={fall:.6e}\" visible=0\nProperty name=\"VELOPWL_SAW\" value=\"{f:.12e}|{a:.12e}|{offset:.12e}|{phase_deg:.12e}\" visible=0\n"
                        ),
                        &format!("pin1=\"{}\" pin2=\"0\"", sx_net(out, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(out, gnd)), (2, "0".into())],
                });
            }
            Element::Comparator {
                id,
                out,
                inp,
                inn,
                voh,
                vol,
                hyst,
            } => {
                let (x, y) = place(&mut placer, "SIMPLIS_DIGI1_COMP_Y", orient.clone());
                insts.push(Inst {
                    symbol: "SIMPLIS_DIGI1_COMP_Y".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "SIMPLIS_DIGI1_COMP_Y",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VOH\" value=\"{voh}\" visible=0\nProperty name=\"VOL\" value=\"{vol}\" visible=0\nProperty name=\"HYSTWD\" value=\"{hyst}\" visible=0\n"
                        ),
                        &format!(
                            "pin1=\"{}\" pin4=\"{}\" pin5=\"{}\"",
                            sx_net(out, gnd),
                            sx_net(inp, gnd),
                            sx_net(inn, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(out, gnd)),
                        (4, canon_net(inp, gnd)),
                        (5, canon_net(inn, gnd)),
                    ],
                });
            }
            Element::SrLatch {
                id,
                out,
                out_bar,
                set,
                reset,
                vth,
                voh,
                vol,
                init_high,
            } => {
                let (x, y) = place(&mut placer, "SIMPLIS_DIGI1_SRLATCH_1_NONE_Y", orient.clone());
                let sob = out_bar
                    .as_deref()
                    .map(|s| canon_net(s, gnd))
                    .unwrap_or_else(|| format!("{id}_QB"));
                let ic = if *init_high { 1 } else { 0 };
                insts.push(Inst {
                    symbol: "SIMPLIS_DIGI1_SRLATCH_1_NONE_Y".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "SIMPLIS_DIGI1_SRLATCH_1_NONE_Y",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"TH\" value=\"{vth}\" visible=0\nProperty name=\"VOH\" value=\"{voh}\" visible=0\nProperty name=\"VOL\" value=\"{vol}\" visible=0\nProperty name=\"IC\" value=\"{ic}\" visible=0\n"
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\" pin4=\"{}\" pin5=\"{}\"",
                            sx_net(out, gnd),
                            sx_net(&sob, gnd),
                            sx_net(set, gnd),
                            sx_net(reset, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(out, gnd)),
                        (2, sob),
                        (4, canon_net(set, gnd)),
                        (5, canon_net(reset, gnd)),
                    ],
                });
            }
            Element::Compensator {
                id,
                comp_type,
                vref,
                vfb,
                out,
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
                let two_pi = 2.0 * std::f64::consts::PI;
                let r1 = r1_ref.max(100.0);
                let fugf = sx_num(f_ugf, ir).max(1.0);
                let fz1 = f_z1
                    .as_ref()
                    .map(|e| sx_num(e, ir))
                    .unwrap_or(fugf * 0.5)
                    .max(1.0);
                let fp1 = f_p1
                    .as_ref()
                    .map(|e| sx_num(e, ir))
                    .unwrap_or(fugf * 10.0)
                    .max(fz1 * 1.1);
                let fz2 = f_z2.as_ref().map(|e| sx_num(e, ir)).unwrap_or(fz1).max(1.0);
                let fp2 = f_p2
                    .as_ref()
                    .map(|e| sx_num(e, ir))
                    .unwrap_or(fp1 * 1.5)
                    .max(fz2 * 1.1);
                let vmin = sx_num(lo, ir);
                let vmax = sx_num(hi, ir);
                let (x, y) = place(&mut placer, "OPAMP_PARAM_V8", orient.clone());
                let sfb = format!("{id}_FB");
                let smid = format!("{id}_MID");
                let sff = format!("{id}_FF");
                insts.push(Inst {
                    symbol: "OPAMP_PARAM_V8".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "OPAMP_PARAM_V8",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}_EA\" visible=1\nProperty name=\"A0\" value=\"100000\" visible=0\nProperty name=\"VMAX\" value=\"{vmax}\" visible=0\nProperty name=\"VMIN\" value=\"{vmin}\" visible=0\nProperty name=\"VELOPWL_COMP\" value=\"{id}|{comp_type}|{vref}|{vfb}|{out}|{fugf:.12e}|{fz1:.12e}|{fp1:.12e}|{fz2:.12e}|{fp2:.12e}|{vmin:.12e}|{vmax:.12e}|{ic:.12e}|{r1:.12e}\" visible=0\n"
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\" pin3=\"0\" pin4=\"0\" pin5=\"{}\"",
                            sx_net(vref, gnd),
                            sx_net(&sfb, gnd),
                            sx_net(out, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(vref, gnd)),
                        (2, sfb.clone()),
                        (3, "0".into()),
                        (4, "0".into()),
                        (5, canon_net(out, gnd)),
                    ],
                });

                let mut add_rc = |sym: &str, rid: String, rv: f64, a: String, b: String, hx: i32, hy: i32| {
                    let (rx, ry) = place_near(&mut placer, sym, "N0", hx, hy);
                    let props = if sym == "res" {
                        format!(
                            "Property name=\"MODEL\" value=\"R\" visible=0\nProperty name=\"REF\" value=\"{rid}\" visible=1\nProperty name=\"VALUE\" value=\"{rv:.6e}\" visible=1\n"
                        )
                    } else {
                        format!(
                            "Property name=\"MODEL\" value=\"C\" visible=0\nProperty name=\"REF\" value=\"{rid}\" visible=1\nProperty name=\"VALUE\" value=\"{rv:.6e}\" visible=1\n"
                        )
                    };
                    insts.push(Inst {
                        symbol: sym.into(),
                        x: rx,
                        y: ry,
                        orient: "N0".into(),
                        body: inst_block(
                            sym,
                            rx,
                            ry,
                            "N0",
                            &props,
                            &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(&a, gnd), sx_net(&b, gnd)),
                        ),
                        pin_nets: vec![(1, a), (2, b)],
                    });
                };

                match comp_type.to_ascii_lowercase().as_str() {
                    "type1" => {
                        let c1 = 1.0 / (two_pi * r1 * fugf);
                        add_rc(
                            "res",
                            format!("{id}_R1"),
                            r1,
                            canon_net(vfb, gnd),
                            sfb.clone(),
                            x - 720,
                            y,
                        );
                        add_rc(
                            "cap",
                            format!("{id}_C1"),
                            c1,
                            sfb,
                            canon_net(out, gnd),
                            x,
                            y - 600,
                        );
                    }
                    "type2" => {
                        let c_tot = 1.0 / (two_pi * r1 * fugf);
                        let c2 = (c_tot * fz1 / fp1).max(1e-15);
                        let c1 = (c_tot - c2).max(1e-15);
                        let r2 = 1.0 / (two_pi * fz1 * c1);
                        add_rc(
                            "res",
                            format!("{id}_R1"),
                            r1,
                            canon_net(vfb, gnd),
                            sfb.clone(),
                            x - 720,
                            y,
                        );
                        add_rc(
                            "res",
                            format!("{id}_R2"),
                            r2,
                            sfb.clone(),
                            smid.clone(),
                            x - 360,
                            y - 600,
                        );
                        add_rc(
                            "cap",
                            format!("{id}_C1"),
                            c1,
                            smid,
                            canon_net(out, gnd),
                            x + 360,
                            y - 600,
                        );
                        add_rc(
                            "cap",
                            format!("{id}_C2"),
                            c2,
                            sfb,
                            canon_net(out, gnd),
                            x,
                            y - 960,
                        );
                    }
                    _ => {
                        let c_tot = 1.0 / (two_pi * r1 * fugf);
                        let c2 = (c_tot * fz1 / fp1).max(1e-15);
                        let c1 = (c_tot - c2).max(1e-15);
                        let r2 = 1.0 / (two_pi * fz1 * c1);
                        let r3 = (r1 * fz2 / (fp2 - fz2).max(1.0)).max(10.0);
                        let c3 = 1.0 / (two_pi * fp2 * r3);
                        add_rc(
                            "res",
                            format!("{id}_R1"),
                            r1,
                            canon_net(vfb, gnd),
                            sfb.clone(),
                            x - 720,
                            y,
                        );
                        add_rc(
                            "res",
                            format!("{id}_R2"),
                            r2,
                            sfb.clone(),
                            smid.clone(),
                            x - 360,
                            y - 600,
                        );
                        add_rc(
                            "cap",
                            format!("{id}_C1"),
                            c1,
                            smid,
                            canon_net(out, gnd),
                            x + 360,
                            y - 600,
                        );
                        add_rc(
                            "cap",
                            format!("{id}_C2"),
                            c2,
                            sfb.clone(),
                            canon_net(out, gnd),
                            x,
                            y - 960,
                        );
                        add_rc(
                            "res",
                            format!("{id}_R3"),
                            r3,
                            canon_net(vfb, gnd),
                            sff.clone(),
                            x - 1080,
                            y - 360,
                        );
                        add_rc("cap", format!("{id}_C3"), c3, sff, sfb, x - 720, y - 360);
                    }
                }
            }
            Element::Vcvs {
                id,
                p,
                n,
                cp,
                cn,
                gain,
            } => {
                let (x, y) = place(&mut placer, "vcvs", orient.clone());
                let g = sx_num(gain, ir);
                insts.push(Inst {
                    symbol: "vcvs".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "vcvs",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"E\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{g}\" visible=1\n"
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\" pin3=\"{}\" pin4=\"{}\"",
                            sx_net(p, gnd),
                            sx_net(n, gnd),
                            sx_net(cp, gnd),
                            sx_net(cn, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(p, gnd)),
                        (2, canon_net(n, gnd)),
                        (3, canon_net(cp, gnd)),
                        (4, canon_net(cn, gnd)),
                    ],
                });
            }
            Element::Vccs {
                id,
                p,
                n,
                cp,
                cn,
                gain,
            } => {
                let (x, y) = place(&mut placer, "vccs", orient.clone());
                let g = sx_num(gain, ir);
                insts.push(Inst {
                    symbol: "vccs".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "vccs",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"G\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{g}\" visible=1\n"
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\" pin3=\"{}\" pin4=\"{}\"",
                            sx_net(p, gnd),
                            sx_net(n, gnd),
                            sx_net(cp, gnd),
                            sx_net(cn, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(p, gnd)),
                        (2, canon_net(n, gnd)),
                        (3, canon_net(cp, gnd)),
                        (4, canon_net(cn, gnd)),
                    ],
                });
            }
            Element::Gain { id, input, out, k } => {
                let (x, y) = place(&mut placer, "velopwl_gain", orient.clone());
                let kv = sx_num(k, ir);
                insts.push(Inst {
                    symbol: "velopwl_gain".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "velopwl_gain",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{kv}\" visible=1\n"
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(out, gnd), sx_net(input, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(out, gnd)), (2, canon_net(input, gnd))],
                });
            }
            Element::AcSource {
                id,
                p,
                n,
                source_type,
                ac_mag,
                ac_phase_deg,
            } => {
                let (x, y) = place(&mut placer, "ac_source", orient.clone());
                let mag = ac_mag.abs().max(1e-12);
                let model = if source_type.eq_ignore_ascii_case("current") {
                    "I"
                } else {
                    "V"
                };
                insts.push(Inst {
                    symbol: "ac_source".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "ac_source",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"MODEL\" value=\"{model}\" visible=0\nProperty name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"AC {mag}\" visible=1\nProperty name=\"VELOPWL_AC_TYPE\" value=\"{source_type}\" visible=0\nProperty name=\"VELOPWL_AC_MAG\" value=\"{mag}\" visible=0\nProperty name=\"VELOPWL_AC_PHASE\" value=\"{ac_phase_deg}\" visible=0\n"
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(p, gnd), sx_net(n, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(p, gnd)), (2, canon_net(n, gnd))],
                });
            }
            Element::BodeProbe { id, num, den, source } => {
                let (x, y) = place(&mut placer, "bode_probe2", orient.clone());
                let src_prop = source
                    .as_deref()
                    .map(|s| format!("Property name=\"VELOPWL_SOURCE\" value=\"{s}\" visible=0\n"))
                    .unwrap_or_default();
                insts.push(Inst {
                    symbol: "bode_probe2".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "bode_probe2",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"BODE\" visible=1\n{src_prop}"
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(num, gnd), sx_net(den, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(num, gnd)), (2, canon_net(den, gnd))],
                });
            }
            Element::NetLabel { net, .. } => {
                let (x, y) = place(
                    &mut placer,
                    if ext == "sxcmp" { "modport" } else { "term" },
                    orient.clone(),
                );
                let sym = if ext == "sxcmp" { "modport" } else { "term" };
                insts.push(Inst {
                    symbol: sym.into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        sym,
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"VALUE\" value=\"{}\" visible=1\n",
                            net.to_ascii_uppercase()
                        ),
                        &format!("pin1=\"{}\"", sx_net(net, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(net, gnd))],
                });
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
                let (x, y) = place(&mut placer, "velopwl_transformer", orient.clone());
                let dcr_prop = dcr
                    .as_ref()
                    .map(|e| {
                        format!(
                            "Property name=\"VELOPWL_DCR\" value=\"{}\" visible=0\n",
                            sx_num(e, ir)
                        )
                    })
                    .unwrap_or_default();
                insts.push(Inst {
                    symbol: "velopwl_transformer".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "velopwl_transformer",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"N_RATIO\" value=\"{}\" visible=0\nProperty name=\"LM\" value=\"{}\" visible=0\nProperty name=\"IC\" value=\"{ic}\" visible=0\n{dcr_prop}",
                            sx_num(n_ratio, ir),
                            sx_num(lm, ir)
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\" pin3=\"{}\" pin4=\"{}\"",
                            sx_net(p1, gnd),
                            sx_net(n1, gnd),
                            sx_net(p2, gnd),
                            sx_net(n2, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(p1, gnd)),
                        (2, canon_net(n1, gnd)),
                        (3, canon_net(p2, gnd)),
                        (4, canon_net(n2, gnd)),
                    ],
                });
            }
            Element::Summer {
                id,
                out,
                ins,
                weights,
            } => {
                let sym = if ins.len() >= 3 {
                    "velopwl_summer3"
                } else {
                    "velopwl_summer2"
                };
                let (x, y) = place(&mut placer, sym, orient.clone());
                let wprop = weights
                    .iter()
                    .enumerate()
                    .map(|(i, w)| format!("W{}={w}", i + 1))
                    .collect::<Vec<_>>()
                    .join("|");
                let in1 = ins.first().cloned().unwrap_or_else(|| "gnd".into());
                let in2 = ins.get(1).cloned().unwrap_or_else(|| "gnd".into());
                let in3 = ins.get(2).cloned().unwrap_or_else(|| "gnd".into());
                let nets = if ins.len() >= 3 {
                    format!(
                        "pin1=\"{}\" pin2=\"{}\" pin3=\"{}\" pin4=\"{}\"",
                        sx_net(out, gnd),
                        sx_net(&in1, gnd),
                        sx_net(&in2, gnd),
                        sx_net(&in3, gnd)
                    )
                } else {
                    format!(
                        "pin1=\"{}\" pin2=\"{}\" pin3=\"{}\"",
                        sx_net(out, gnd),
                        sx_net(&in1, gnd),
                        sx_net(&in2, gnd)
                    )
                };
                let mut pin_nets = vec![
                    (1, canon_net(out, gnd)),
                    (2, canon_net(&in1, gnd)),
                    (3, canon_net(&in2, gnd)),
                ];
                if ins.len() >= 3 {
                    pin_nets.push((4, canon_net(&in3, gnd)));
                }
                insts.push(Inst {
                    symbol: sym.into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        sym,
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VELOPWL_WEIGHTS\" value=\"{wprop}\" visible=0\n"
                        ),
                        &nets,
                    ),
                    pin_nets,
                });
            }
            Element::Integrator {
                id,
                out,
                input,
                k,
                ic,
            } => {
                let (x, y) = place(&mut placer, "velopwl_integrator", orient.clone());
                insts.push(Inst {
                    symbol: "velopwl_integrator".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "velopwl_integrator",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"VALUE\" value=\"{}\" visible=1\nProperty name=\"IC\" value=\"{ic}\" visible=0\n",
                            sx_num(k, ir)
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(out, gnd), sx_net(input, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(out, gnd)), (2, canon_net(input, gnd))],
                });
            }
            Element::Limiter {
                id,
                out,
                input,
                lo,
                hi,
            } => {
                let (x, y) = place(&mut placer, "velopwl_limiter", orient.clone());
                insts.push(Inst {
                    symbol: "velopwl_limiter".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "velopwl_limiter",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"LO\" value=\"{}\" visible=0\nProperty name=\"HI\" value=\"{}\" visible=0\n",
                            sx_num(lo, ir),
                            sx_num(hi, ir)
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(out, gnd), sx_net(input, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(out, gnd)), (2, canon_net(input, gnd))],
                });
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
                let (x, y) = place(&mut placer, "velopwl_deadtime", orient.clone());
                insts.push(Inst {
                    symbol: "velopwl_deadtime".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "velopwl_deadtime",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"TDEAD\" value=\"{}\" visible=0\nProperty name=\"TH\" value=\"{vth}\" visible=0\nProperty name=\"VOH\" value=\"{voh}\" visible=0\nProperty name=\"VOL\" value=\"{vol}\" visible=0\n",
                            sx_num(t_dead, ir)
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\" pin3=\"{}\"",
                            sx_net(input, gnd),
                            sx_net(out_hi, gnd),
                            sx_net(out_lo, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(input, gnd)),
                        (2, canon_net(out_hi, gnd)),
                        (3, canon_net(out_lo, gnd)),
                    ],
                });
            }
            Element::And {
                id,
                out,
                ins,
                vth,
                voh,
                vol,
            }
            | Element::Or {
                id,
                out,
                ins,
                vth,
                voh,
                vol,
            }
            | Element::Nand {
                id,
                out,
                ins,
                vth,
                voh,
                vol,
            }
            | Element::Nor {
                id,
                out,
                ins,
                vth,
                voh,
                vol,
            }
            | Element::Xor {
                id,
                out,
                ins,
                vth,
                voh,
                vol,
            } => {
                let sym = match el {
                    Element::And { .. } => "velopwl_and2",
                    Element::Or { .. } => "velopwl_or2",
                    Element::Nand { .. } => "velopwl_nand2",
                    Element::Nor { .. } => "velopwl_nor2",
                    _ => "velopwl_xor2",
                };
                let (x, y) = place(&mut placer, sym, orient.clone());
                let in1 = ins.first().cloned().unwrap_or_else(|| "gnd".into());
                let in2 = ins.get(1).cloned().unwrap_or_else(|| in1.clone());
                insts.push(Inst {
                    symbol: sym.into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        sym,
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"TH\" value=\"{vth}\" visible=0\nProperty name=\"VOH\" value=\"{voh}\" visible=0\nProperty name=\"VOL\" value=\"{vol}\" visible=0\n"
                        ),
                        &format!(
                            "pin1=\"{}\" pin2=\"{}\" pin3=\"{}\"",
                            sx_net(out, gnd),
                            sx_net(&in1, gnd),
                            sx_net(&in2, gnd)
                        ),
                    ),
                    pin_nets: vec![
                        (1, canon_net(out, gnd)),
                        (2, canon_net(&in1, gnd)),
                        (3, canon_net(&in2, gnd)),
                    ],
                });
            }
            Element::Not {
                id,
                out,
                input,
                vth,
                voh,
                vol,
            } => {
                let (x, y) = place(&mut placer, "velopwl_not", orient.clone());
                insts.push(Inst {
                    symbol: "velopwl_not".into(),
                    x,
                    y,
                    orient: orient.clone(),
                    body: inst_block(
                        "velopwl_not",
                        x,
                        y,
                        &orient,
                        &format!(
                            "Property name=\"REF\" value=\"{id}\" visible=1\nProperty name=\"TH\" value=\"{vth}\" visible=0\nProperty name=\"VOH\" value=\"{voh}\" visible=0\nProperty name=\"VOL\" value=\"{vol}\" visible=0\n"
                        ),
                        &format!("pin1=\"{}\" pin2=\"{}\"", sx_net(out, gnd), sx_net(input, gnd)),
                    ),
                    pin_nets: vec![(1, canon_net(out, gnd)), (2, canon_net(input, gnd))],
                });
            }
        }
    }

    // Ground symbols: one per unique ground pin, placed on a stub so boxes do not overlap.
    let mut pin_sites: Vec<(Pt, String)> = Vec::new();
    for inst in &insts {
        for (ord, pt) in world_pins(inst) {
            if let Some((_, net)) = inst.pin_nets.iter().find(|(o, _)| *o == ord) {
                pin_sites.push((pt, net.clone()));
            }
        }
    }

    let mut gnd_pins: Vec<Pt> = pin_sites
        .iter()
        .filter(|(_, n)| n == "0")
        .map(|(p, _)| *p)
        .collect();
    gnd_pins.sort_by_key(|p| (p.x, p.y));
    gnd_pins.dedup();

    let mut extra_wires: Vec<(WireSeg, String)> = Vec::new();
    for pin in &gnd_pins {
        let (gx, gy) = place_near(&mut placer, "gnd", "N0", pin.x, pin.y + 240);
        insts.push(Inst {
            symbol: "gnd".into(),
            x: gx,
            y: gy,
            orient: "N0".into(),
            body: inst_block(
                "gnd",
                gx,
                gy,
                "N0",
                "Property name=\"VALUE\" value=\"0\" visible=0\n",
                "pin1=\"0\"",
            ),
            pin_nets: vec![(1, "0".into())],
        });
        extra_wires.push((
            WireSeg {
                x1: pin.x,
                y1: pin.y,
                x2: gx,
                y2: gy,
            },
            "0".into(),
        ));
    }

    // Rebuild pin sites after gnd instances.
    pin_sites.clear();
    let mut obstacles: Vec<BBox> = Vec::new();
    for inst in &insts {
        obstacles.push(world_keep(inst).inflate(GRID / 2));
        for (ord, pt) in world_pins(inst) {
            if let Some((_, net)) = inst.pin_nets.iter().find(|(o, _)| *o == ord) {
                pin_sites.push((pt, net.clone()));
            }
        }
    }

    let mut nets: BTreeMap<String, Vec<Pt>> = BTreeMap::new();
    for (pt, net) in &pin_sites {
        nets.entry(net.clone()).or_default().push(*pt);
    }

    let mut wires: Vec<(WireSeg, String)> = extra_wires;
    let high_fanout = 4usize;
    for (net, pins) in &nets {
        if net == "0" {
            continue;
        }
        let mut uniq = pins.clone();
        uniq.sort_by_key(|p| (p.x, p.y));
        uniq.dedup();
        if uniq.len() >= high_fanout {
            // High-fanout: one term per pin, aligned to the exact pin coordinate.
            for p in &uniq {
                let (tx, ty) = (p.x, p.y);
                // Place term at the pin itself only if the term box does not collide;
                // otherwise stub to a nearby free term.
                let term_box = transform_bbox(tx, ty, "N0", symbol_keep("term")).inflate(GRID / 2);
                let collide = placer.occupied().iter().any(|o| o.overlaps(term_box));
                let (px, py) = if collide {
                    place_near(&mut placer, "term", "N0", tx + 360, ty)
                } else {
                    placer.reserve(term_box);
                    (tx, ty)
                };
                insts.push(Inst {
                    symbol: "term".into(),
                    x: px,
                    y: py,
                    orient: "N0".into(),
                    body: inst_block(
                        "term",
                        px,
                        py,
                        "N0",
                        &format!(
                            "Property name=\"VALUE\" value=\"{}\" visible=1\n",
                            net.to_ascii_uppercase()
                        ),
                        &format!("pin1=\"{}\"", sx_net(net, gnd)),
                    ),
                    pin_nets: vec![(1, net.clone())],
                });
                if px != tx || py != ty {
                    wires.push((
                        WireSeg {
                            x1: tx,
                            y1: ty,
                            x2: px,
                            y2: py,
                        },
                        net.clone(),
                    ));
                }
            }
        } else if uniq.len() >= 2 {
            for w in route_net(&uniq, &obstacles, GRID) {
                wires.push((w, net.clone()));
            }
        } else if let Some(p) = uniq.first() {
            let (tx, ty) = place_near(&mut placer, "term", "N0", p.x + 360, p.y);
            insts.push(Inst {
                symbol: "term".into(),
                x: tx,
                y: ty,
                orient: "N0".into(),
                body: inst_block(
                    "term",
                    tx,
                    ty,
                    "N0",
                    &format!(
                        "Property name=\"VALUE\" value=\"{}\" visible=1\n",
                        net.to_ascii_uppercase()
                    ),
                    &format!("pin1=\"{}\"", sx_net(net, gnd)),
                ),
                pin_nets: vec![(1, net.clone())],
            });
            wires.push((
                WireSeg {
                    x1: p.x,
                    y1: p.y,
                    x2: tx,
                    y2: ty,
                },
                net.clone(),
            ));
        }
    }

    for inst in &insts {
        out.push_str(&emit_instance(inst));
    }

    // Orthogonalize any leftover diagonal stub by emitting an L pair.
    for (w, net) in &wires {
        let segs = if w.x1 == w.x2 || w.y1 == w.y2 {
            vec![*w]
        } else {
            vec![
                WireSeg {
                    x1: w.x1,
                    y1: w.y1,
                    x2: w.x2,
                    y2: w.y1,
                },
                WireSeg {
                    x1: w.x2,
                    y1: w.y1,
                    x2: w.x2,
                    y2: w.y2,
                },
            ]
        };
        for s in segs {
            if s.x1 == s.x2 && s.y1 == s.y2 {
                continue;
            }
            out.push_str(&format!(
                ".Wire\nAttributes x1={} y1={} x2={} y2={}\nProperty name=\"NetName\" value=\"{}\" visible=0\n.EndWire\n",
                s.x1,
                s.y1,
                s.x2,
                s.y2,
                sx_net(net, gnd)
            ));
        }
    }

    let (t_start, t_end) = ir
        .analyses
        .first()
        .map(|a| match a {
            Analysis::Transient(ta) => (ta.t_start, ta.t_end),
            _ => (0.0, 500e-6),
        })
        .unwrap_or((0.0, 500e-6));
    let pop_line = detected_fsw
        .map(|f| format!("\\n.pop TRIG_GATE={{0}} MAX_PERIOD={:.6e}", 1.0 / f))
        .unwrap_or_default();
    let text_y = insts.iter().map(|i| world_keep(i).y2).max().unwrap_or(2400) + 480;
    out.push_str(&format!(
        "Text value=\".simulator SIMPLIS\\n.tran {t_end} {t_start}{pop_line}\\n.simulator DEFAULT\\n\" x=600 y={text_y}\n"
    ));
    out.push_str("SimulatorMode value=\"Simplis\"\n");
    out.push_str(".EndSchematic\n");
    out.push_str(".EndComponent\n");

    warnings.sort();
    warnings.dedup();
    ExportedNetlist {
        format: ext.to_string(),
        filename: format!("{base_name}.{ext}"),
        content: out,
        warnings,
    }
}
