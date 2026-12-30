//! Built-in customized PiAgent (Power-Electronics Intelligence Agent) backend.
//! Executes real VeloPWL simulation/stability tools, synthesizes & edits CircuitIR topologies,
//! and returns structured quantitative diagnostics (Floquet, damping, subharmonic, multi-toggle, AC).

use serde_json::{json, Value};
use std::collections::BTreeMap;
use velopwl_core::ac::{sweep_control_to_output, sweep_loop_gain, AcOptions};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::{solve_pop_with, PopOptions, PopResult};
use velopwl_core::stability::{analyze_stability, StabilityReport};
use velopwl_ir::{
    Analysis, CircuitIR, Element, Meta, NumExpr, OnOff, SwitchControl, TransientAnalysis, Waveform,
};

fn pop_auto(net: &Netlist) -> PopResult {
    let p = solve_pop_with(net, &PopOptions::default());
    if p.converged {
        return p;
    }
    let q = solve_pop_with(
        net,
        &PopOptions {
            tol: 5.0e-3,
            rel_tol: 1.0e-3,
            ..PopOptions::default()
        },
    );
    if q.converged {
        q
    } else {
        p
    }
}

fn has_control(ir: &CircuitIR) -> bool {
    ir.elements.iter().any(|e| {
        matches!(
            e,
            Element::Comparator { .. } | Element::Sawtooth { .. }
        )
    })
}

fn find_ref_id(ir: &CircuitIR) -> String {
    ir.elements
        .iter()
        .find_map(|e| match e {
            Element::Vsource { id, .. } if id.to_ascii_uppercase().contains("REF") => {
                Some(id.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| "VREF".to_string())
}

pub fn run_full_stability(ir: &CircuitIR) -> Result<(PopResult, StabilityReport), String> {
    let net = Netlist::from_ir(ir).map_err(|e| format!("netlist compile: {e}"))?;
    let pop = pop_auto(&net);
    let opt = AcOptions::default();
    let (mode, ac) = if has_control(ir) {
        let sid = find_ref_id(ir);
        ("loop_gain", sweep_loop_gain(&net, &pop, &sid, &opt))
    } else {
        ("gvd", sweep_control_to_output(&net, &pop, &opt))
    };
    let report = analyze_stability(&net, &pop, Some((mode, &ac)));
    Ok((pop, report))
}

fn extract_number_before(text: &str, units: &[&str]) -> Option<f64> {
    let low = text.to_ascii_lowercase();
    for u in units {
        let mut start = 0usize;
        while let Some(pos) = low[start..].find(u) {
            let abs = start + pos;
            let prefix = low[..abs].trim_end();
            let mut i = prefix.len();
            let bytes = prefix.as_bytes();
            while i > 0 && (bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.') {
                i -= 1;
            }
            if i < prefix.len() {
                if let Ok(v) = prefix[i..].parse::<f64>() {
                    return Some(v);
                }
            }
            start = abs + u.len();
        }
    }
    None
}

fn extract_all_voltages(text: &str) -> Vec<f64> {
    let low = text.to_ascii_lowercase();
    let bytes = low.as_bytes();
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i].is_ascii_digit() {
            let s = i;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                i += 1;
            }
            let mut j = i;
            while j < bytes.len() && bytes[j] == b' ' {
                j += 1;
            }
            if j < bytes.len() && bytes[j] == b'v' {
                let next_ok = j + 1 == bytes.len() || !bytes[j + 1].is_ascii_alphabetic();
                if next_ok {
                    if let Ok(v) = low[s..i].parse::<f64>() {
                        out.push(v);
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    out
}

fn synth_buck(vin: f64, vout: f64, fsw: f64, rload: f64, closed_loop: bool) -> CircuitIR {
    let d = (vout / vin).clamp(0.08, 0.88);
    let i_out = (vout / rload).max(0.2);
    let l = ((vin - vout) * d / (fsw * (0.3 * i_out).max(0.15))).clamp(1e-6, 1e-3);
    let l_round = (l * 1e6).round() * 1e-6;
    let c_round = 220e-6;
    let esr = 0.06;
    let dcr = 0.02;

    let mut parameters = BTreeMap::new();
    parameters.insert("Vin".into(), vin);
    parameters.insert("fsw".into(), fsw);
    parameters.insert("L".into(), l_round.max(4.7e-6));
    parameters.insert("Rdcr".into(), dcr);
    parameters.insert("C".into(), c_round);
    parameters.insert("Resr".into(), esr);
    parameters.insert("Rload".into(), rload);

    let mut nodes = vec!["gnd".into(), "vin".into(), "sw".into(), "vout".into()];
    let mut signals = Vec::new();
    let mut elements = vec![Element::Vsource {
        id: "V1".into(),
        p: "vin".into(),
        n: "gnd".into(),
        waveform: Waveform::Dc {
            value: NumExpr::Param("$Vin".into()),
        },
    }];

    if closed_loop {
        parameters.insert("Vref".into(), vout);
        parameters.insert("Kp".into(), 0.025);
        parameters.insert("Ki".into(), 60.0);
        parameters.insert("Dmin".into(), 0.05);
        parameters.insert("Dmax".into(), 0.9);
        nodes.push("vref".into());
        signals = vec![
            "err".into(),
            "prop".into(),
            "integ".into(),
            "ctrl".into(),
            "dctrl".into(),
            "ramp".into(),
            "gate".into(),
        ];
        elements.push(Element::Vsource {
            id: "VREF".into(),
            p: "vref".into(),
            n: "gnd".into(),
            waveform: Waveform::Dc {
                value: NumExpr::Param("$Vref".into()),
            },
        });
        elements.push(Element::PwlSwitch {
            id: "S1".into(),
            p: "vin".into(),
            n: "sw".into(),
            on: OnOff {
                r: NumExpr::Number(0.05),
            },
            off: OnOff {
                r: NumExpr::Number(1e7),
            },
            control: SwitchControl::Signal {
                signal: "gate".into(),
                vth: 0.5,
            },
        });
    } else {
        parameters.insert("D".into(), d);
        elements.push(Element::PwlSwitch {
            id: "S1".into(),
            p: "vin".into(),
            n: "sw".into(),
            on: OnOff {
                r: NumExpr::Number(0.05),
            },
            off: OnOff {
                r: NumExpr::Number(1e7),
            },
            control: SwitchControl::Clock {
                freq: NumExpr::Param("$fsw".into()),
                duty: NumExpr::Param("$D".into()),
                phase_deg: 0.0,
            },
        });
    }

    elements.push(Element::Diode {
        id: "D1".into(),
        anode: "gnd".into(),
        cathode: "sw".into(),
        vf: NumExpr::Number(0.3),
        ron: NumExpr::Number(0.02),
        roff: NumExpr::Number(1e8),
    });
    elements.push(Element::Inductor {
        id: "L1".into(),
        p: "sw".into(),
        n: "vout".into(),
        l: NumExpr::Param("$L".into()),
        ic: 0.0,
        dcr: Some(NumExpr::Param("$Rdcr".into())),
    });
    elements.push(Element::Capacitor {
        id: "C1".into(),
        p: "vout".into(),
        n: "gnd".into(),
        c: NumExpr::Param("$C".into()),
        ic: 0.0,
        esr: Some(NumExpr::Param("$Resr".into())),
        esl: None,
    });
    elements.push(Element::Resistor {
        id: "R1".into(),
        p: "vout".into(),
        n: "gnd".into(),
        r: NumExpr::Param("$Rload".into()),
    });

    if closed_loop {
        elements.extend([
            Element::Summer {
                id: "SUMERR".into(),
                out: "err".into(),
                ins: vec!["vref".into(), "vout".into()],
                weights: vec![1.0, -1.0],
            },
            Element::Gain {
                id: "GAIN".into(),
                out: "prop".into(),
                input: "err".into(),
                k: NumExpr::Param("$Kp".into()),
            },
            Element::Integrator {
                id: "INT".into(),
                out: "integ".into(),
                input: "err".into(),
                k: NumExpr::Param("$Ki".into()),
                ic: d,
            },
            Element::Summer {
                id: "SUMCTRL".into(),
                out: "ctrl".into(),
                ins: vec!["prop".into(), "integ".into()],
                weights: vec![1.0, 1.0],
            },
            Element::Limiter {
                id: "LIM".into(),
                out: "dctrl".into(),
                input: "ctrl".into(),
                lo: NumExpr::Param("$Dmin".into()),
                hi: NumExpr::Param("$Dmax".into()),
            },
            Element::Sawtooth {
                id: "RAMP".into(),
                out: "ramp".into(),
                freq: NumExpr::Param("$fsw".into()),
                amp: NumExpr::Number(1.0),
                offset: 0.0,
                phase_deg: 0.0,
            },
            Element::Comparator {
                id: "CMP".into(),
                out: "gate".into(),
                inp: "dctrl".into(),
                inn: "ramp".into(),
                voh: 1.0,
                vol: 0.0,
                hyst: 0.0,
            },
        ]);
    }

    CircuitIR {
        schema_version: "0.1.0".into(),
        meta: Meta {
            name: format!(
                "piagent-buck-{}v-{}v-{}",
                vin.round() as i32,
                vout.round() as i32,
                if closed_loop { "cl" } else { "ol" }
            ),
            description: format!("Synthesized by PiAgent: {vin}V -> {vout}V @ {:.0}kHz", fsw / 1e3),
            tags: vec!["piagent".into(), "buck".into()],
        },
        parameters,
        nodes,
        ground: "gnd".into(),
        signals,
        elements,
        analyses: vec![Analysis::Transient(TransientAnalysis {
            id: "tran".into(),
            t_end: 0.02,
            t_start: 0.0,
            h_init: 1e-9,
            h_min: 1e-12,
            h_max: 1e-7,
            metrics_window_cycles: 4,
            probes: vec!["v(vout)".into(), "i(L1)".into(), "v(sw)".into()],
        })],
    }
}

fn synth_boost(vin: f64, vout: f64, fsw: f64, rload: f64) -> CircuitIR {
    let d = (1.0 - vin / vout.max(vin * 1.15)).clamp(0.1, 0.8);
    let mut parameters = BTreeMap::new();
    parameters.insert("Vin".into(), vin);
    parameters.insert("D".into(), d);
    parameters.insert("fsw".into(), fsw);
    parameters.insert("L".into(), 100e-6);
    parameters.insert("Rdcr".into(), 0.02);
    parameters.insert("C".into(), 100e-6);
    parameters.insert("Resr".into(), 0.05);
    parameters.insert("Rload".into(), rload);

    CircuitIR {
        schema_version: "0.1.0".into(),
        meta: Meta {
            name: format!("piagent-boost-{}v-{}v", vin.round() as i32, vout.round() as i32),
            description: format!("Synthesized by PiAgent: Boost {vin}V -> {vout}V @ {:.0}kHz", fsw / 1e3),
            tags: vec!["piagent".into(), "boost".into()],
        },
        parameters,
        nodes: vec!["gnd".into(), "vin".into(), "sw".into(), "vout".into()],
        ground: "gnd".into(),
        signals: vec![],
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
                ic: 0.0,
                dcr: Some(NumExpr::Param("$Rdcr".into())),
            },
            Element::PwlSwitch {
                id: "S1".into(),
                p: "sw".into(),
                n: "gnd".into(),
                on: OnOff {
                    r: NumExpr::Number(0.04),
                },
                off: OnOff {
                    r: NumExpr::Number(1e7),
                },
                control: SwitchControl::Clock {
                    freq: NumExpr::Param("$fsw".into()),
                    duty: NumExpr::Param("$D".into()),
                    phase_deg: 0.0,
                },
            },
            Element::Diode {
                id: "D1".into(),
                anode: "sw".into(),
                cathode: "vout".into(),
                vf: NumExpr::Number(0.35),
                ron: NumExpr::Number(0.03),
                roff: NumExpr::Number(1e8),
            },
            Element::Capacitor {
                id: "C1".into(),
                p: "vout".into(),
                n: "gnd".into(),
                c: NumExpr::Param("$C".into()),
                ic: 0.0,
                esr: Some(NumExpr::Param("$Resr".into())),
                esl: None,
            },
            Element::Resistor {
                id: "R1".into(),
                p: "vout".into(),
                n: "gnd".into(),
                r: NumExpr::Param("$Rload".into()),
            },
        ],
        analyses: vec![Analysis::Transient(TransientAnalysis {
            id: "tran".into(),
            t_end: 0.025,
            t_start: 0.0,
            h_init: 1e-9,
            h_min: 1e-12,
            h_max: 1e-7,
            metrics_window_cycles: 4,
            probes: vec!["v(vout)".into(), "i(L1)".into(), "v(sw)".into()],
        })],
    }
}

fn format_stability_markdown(pop: &PopResult, st: &StabilityReport) -> String {
    let mut s = String::new();
    s.push_str(&format!(
        "### 稳定性与动态健康诊断 (`{}`)\n",
        st.overall_health
    ));
    s.push_str(&format!(
        "- **POP 稳态**：{}（{} iter, residual={:.2e}），模式 `{}`，Vout={:.4} V，纹波={:.2} mV，效率={:.2}%\n",
        if st.pop_converged { "收敛" } else { "未收敛" },
        pop.iterations,
        st.pop_residual,
        pop.metrics.mode,
        pop.metrics.vout_avg,
        pop.metrics.vout_ripple_pp * 1000.0,
        pop.metrics.efficiency_pct
    ));
    s.push_str(&format!(
        "- **Floquet 特征值与阻尼**：最大乘子 `|λ|_max = {:.4}`（{}），主导阻尼比 `ζ = {}`（{}）{}\n",
        st.max_floquet_mag,
        if st.floquet_stable { "单位圆内稳定" } else { "失稳/临界" },
        st.dominant_damping_ratio
            .map(|z| format!("{z:.3}"))
            .unwrap_or_else(|| "—".into()),
        st.damping_classification,
        st.dominant_osc_freq_hz
            .map(|f| format!("，振荡频率约 {:.1} Hz", f))
            .unwrap_or_default()
    ));
    s.push_str(&format!(
        "- **次谐波振荡检测**：{}\n",
        if st.subharmonic_risk {
            format!(
                "⚠️ 存在风险（{}）",
                st.subharmonic_reason.as_deref().unwrap_or("临界")
            )
        } else {
            "✅ 未检测到倍周期/次谐波失稳".into()
        }
    ));
    s.push_str(&format!(
        "- **单周期切换/多跳**：{}（{}）\n",
        if st.cycle_events.multi_toggle_detected {
            "⚠️ 检测到一周期多跳"
        } else {
            "✅ 单周期切换正常"
        },
        st.cycle_events.notes.join("；")
    ));
    if let Some(ref a) = st.ac_summary {
        s.push_str(&format!(
            "- **AC 频域裕度 (`{}`)**：DC={:.2} dB，0 dB 穿越 {} 次，最差 fc={}，最差 PM={}，GM={}{}\n",
            a.mode,
            a.dc_gain_db,
            a.crossings_count,
            a.worst_fc_hz
                .map(|f| format!("{f:.1} Hz"))
                .unwrap_or_else(|| "—".into()),
            a.worst_phase_margin_deg
                .map(|p| format!("{p:.1}°"))
                .unwrap_or_else(|| "—".into()),
            a.gain_margin_db
                .map(|g| format!("{g:.1} dB"))
                .unwrap_or_else(|| "—".into()),
            if a.rhpz_suspected { "，⚠️ 检测到 RHPZ" } else { "" }
        ));
    }
    if !st.recommendations.is_empty() {
        s.push_str("\n**工程优化建议**：\n");
        for r in &st.recommendations {
            s.push_str(&format!("- {r}\n"));
        }
    }
    s
}

pub fn handle_piagent_chat(message: &str, circuit: Option<CircuitIR>) -> Value {
    let low = message.to_ascii_lowercase();
    let mut tool_trace: Vec<Value> = Vec::new();

    // 1) Synthesize a new schematic from natural language
    let wants_create = low.contains("创建")
        || low.contains("新建")
        || low.contains("生成")
        || low.contains("搭一个")
        || low.contains("设计")
        || low.contains("create")
        || low.contains("design")
        || low.contains("build");

    if wants_create && (low.contains("buck") || low.contains("boost") || low.contains("降压") || low.contains("升压")) {
        let volts = extract_all_voltages(message);
        let is_boost = low.contains("boost") || low.contains("升压");
        let closed = low.contains("闭环") || low.contains("稳压") || low.contains("closed");
        let fsw = extract_number_before(message, &["khz"]).map(|k| k * 1e3).unwrap_or(200_000.0);
        let (vin, vout) = if volts.len() >= 2 {
            (volts[0], volts[1])
        } else if is_boost {
            (12.0, 24.0)
        } else {
            (12.0, 5.0)
        };
        let rload = if is_boost { 20.0 } else { 5.0 };
        let proposed = if is_boost {
            synth_boost(vin, vout, fsw, rload)
        } else {
            synth_buck(vin, vout, fsw, rload, closed)
        };
        tool_trace.push(json!({"tool": "synthesize_circuit", "ok": true, "topology": if is_boost {"boost"} else {"buck"}, "vin": vin, "vout": vout, "fsw_hz": fsw, "closed_loop": closed}));

        let (reply, stab_val) = match run_full_stability(&proposed) {
            Ok((pop, st)) => {
                tool_trace.push(json!({"tool": "analyze_stability", "health": st.overall_health, "vout_avg": pop.metrics.vout_avg}));
                let mut text = format!(
                    "已为你协同生成 **{} ({}V → {}V @ {:.0} kHz)** 原理图（含原生电感 DCR 与电容 ESR 寄生），并完成了实机 POP + AC + Floquet 稳定性验证：\n\n",
                    if is_boost { "Boost 升压" } else if closed { "闭环稳压 Buck" } else { "开环 Buck" },
                    vin,
                    vout,
                    fsw / 1e3
                );
                text.push_str(&format_stability_markdown(&pop, &st));
                text.push_str("\n点击下方 **「应用到画布」** 即可直接加载并继续编辑。");
                (text, serde_json::to_value(&st).unwrap_or(Value::Null))
            }
            Err(e) => (format!("已生成原理图草案，但预验证返回：{e}"), Value::Null),
        };
        return json!({
            "reply": reply,
            "toolTrace": tool_trace,
            "stability": stab_val,
            "proposedCircuit": serde_json::to_value(&proposed).unwrap_or(Value::Null)
        });
    }

    let Some(cir) = circuit else {
        return json!({
            "reply": "当前画布为空。你可以让我**协同创建电路**（例如：“帮我设计一个 24V 转 12V 150kHz 闭环 Buck” 或 “创建一个 12V 转 36V Boost”），或先在顶部加载一个示例电路让我进行稳定性体检。",
            "toolTrace": tool_trace,
            "stability": Value::Null,
            "proposedCircuit": Value::Null
        });
    };

    // 2) Auto-stabilize / damp / add ESR/DCR / fix oscillation
    let wants_fix = low.contains("消除")
        || low.contains("稳定")
        || low.contains("阻尼")
        || low.contains("修复")
        || low.contains("优化")
        || low.contains("加")
        || low.contains("stabilize")
        || low.contains("fix")
        || low.contains("esr")
        || low.contains("dcr")
        || low.contains("esl");

    if wants_fix && !low.contains("分析") && !low.contains("有没有") && !low.contains("检查") {
        let mut next = cir.clone();
        let esr_val = extract_number_before(message, &["mω", "mohm", "m"])
            .filter(|_| low.contains("esr"))
            .map(|v| v * 1e-3)
            .unwrap_or(0.08);
        let dcr_val = extract_number_before(message, &["mω", "mohm", "m"])
            .filter(|_| low.contains("dcr"))
            .map(|v| v * 1e-3)
            .unwrap_or(0.02);
        let esl_val = extract_number_before(message, &["nh"])
            .map(|v| v * 1e-9);

        let mut changes = Vec::new();
        for el in &mut next.elements {
            match el {
                Element::Capacitor { id, esr, esl, .. } => {
                    if low.contains("esr") || low.contains("稳定") || low.contains("阻尼") || low.contains("振荡") || low.contains("震荡") || low.contains("优化") || low.contains("stabilize") {
                        *esr = Some(NumExpr::Number(esr_val));
                        changes.push(format!("{id}.esr = {:.0} mΩ", esr_val * 1e3));
                    }
                    if let Some(lv) = esl_val {
                        *esl = Some(NumExpr::Number(lv));
                        changes.push(format!("{id}.esl = {:.1} nH", lv * 1e9));
                    }
                }
                Element::Inductor { id, dcr, .. } => {
                    if low.contains("dcr") || low.contains("稳定") || low.contains("优化") || low.contains("stabilize") {
                        *dcr = Some(NumExpr::Number(dcr_val));
                        changes.push(format!("{id}.dcr = {:.0} mΩ", dcr_val * 1e3));
                    }
                }
                _ => {}
            }
        }
        if has_control(&next)
            && (low.contains("稳定") || low.contains("阻尼") || low.contains("振荡") || low.contains("震荡") || low.contains("优化") || low.contains("stabilize") || low.contains("fix"))
        {
            if next.parameters.contains_key("Kp") {
                next.parameters.insert("Kp".into(), 0.025);
                changes.push("Kp → 0.025".into());
            }
            if next.parameters.contains_key("Ki") {
                next.parameters.insert("Ki".into(), 60.0);
                changes.push("Ki → 60".into());
            }
        }
        tool_trace.push(json!({"tool": "patch_circuit", "changes": changes}));
        match run_full_stability(&next) {
            Ok((pop, st)) => {
                tool_trace.push(json!({"tool": "analyze_stability", "health": st.overall_health}));
                let mut reply = format!(
                    "已为你生成优化方案（改动：{}），并完成了实机重算验证：\n\n",
                    changes.join("，")
                );
                reply.push_str(&format_stability_markdown(&pop, &st));
                reply.push_str("\n点击 **「应用到画布」** 立即生效（支持 `Ctrl+Z` 随时撤销）。");
                return json!({
                    "reply": reply,
                    "toolTrace": tool_trace,
                    "stability": serde_json::to_value(&st).unwrap_or(Value::Null),
                    "proposedCircuit": serde_json::to_value(&next).unwrap_or(Value::Null)
                });
            }
            Err(e) => {
                return json!({
                    "reply": format!("尝试优化电路时仿真报错：{e}"),
                    "toolTrace": tool_trace,
                    "stability": Value::Null,
                    "proposedCircuit": Value::Null
                });
            }
        }
    }

    // 3) Default / Diagnostic query: run full quantitative stability audit on current circuit
    let v_diags = velopwl_ir::validate(&cir);
    if !v_diags.is_empty() {
        tool_trace.push(json!({"tool": "validate_circuit", "valid": false, "count": v_diags.len()}));
        let mut msg = format!("当前原理图有 **{} 条拓扑/参数错误**，暂时无法仿真：\n", v_diags.len());
        for d in &v_diags {
            msg.push_str(&format!("- `{}`: {}\n", d.code, d.message));
        }
        return json!({
            "reply": msg,
            "toolTrace": tool_trace,
            "stability": Value::Null,
            "proposedCircuit": Value::Null
        });
    }

    match run_full_stability(&cir) {
        Ok((pop, st)) => {
            tool_trace.push(json!({"tool": "validate_circuit", "valid": true}));
            tool_trace.push(json!({"tool": "analyze_stability", "health": st.overall_health, "max_floquet_mag": st.max_floquet_mag, "multi_toggle": st.cycle_events.multi_toggle_detected}));
            let reply = format_stability_markdown(&pop, &st);
            json!({
                "reply": reply,
                "toolTrace": tool_trace,
                "stability": serde_json::to_value(&st).unwrap_or(Value::Null),
                "proposedCircuit": Value::Null
            })
        }
        Err(e) => json!({
            "reply": format!("稳定性分析执行失败：{e}"),
            "toolTrace": tool_trace,
            "stability": Value::Null,
            "proposedCircuit": Value::Null
        }),
    }
}
