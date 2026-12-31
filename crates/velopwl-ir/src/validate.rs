//! Structural / topological validation for CircuitIR 0.1.0.
//!
//! Codes follow docs/design/00-architecture-m0-m1.md §2.6.  validate() is pure:
//! it never mutates the IR.  An empty Vec means the IR is eligible for the solver.

use crate::diagnostics::Diagnostic;
use crate::model::{Analysis, CircuitIR, Element};
use crate::params::NumExpr;
use serde_json::json;
use std::collections::{BTreeMap, BTreeSet};

struct Dsu {
    p: Vec<usize>,
}

impl Dsu {
    fn new(n: usize) -> Self {
        Self { p: (0..n).collect() }
    }
    fn find(&mut self, mut x: usize) -> usize {
        while self.p[x] != x {
            self.p[x] = self.p[self.p[x]];
            x = self.p[x];
        }
        x
    }
    fn union(&mut self, a: usize, b: usize) -> bool {
        let ra = self.find(a);
        let rb = self.find(b);
        if ra == rb {
            false
        } else {
            self.p[ra] = rb;
            true
        }
    }
}

fn node_terms(e: &Element) -> Vec<&str> {
    match e {
        Element::Resistor { p, n, .. }
        | Element::Capacitor { p, n, .. }
        | Element::Inductor { p, n, .. }
        | Element::Vsource { p, n, .. }
        | Element::Isource { p, n, .. }
        | Element::AcSource { p, n, .. }
        | Element::PwlSwitch { p, n, .. } => vec![p, n],
        Element::Diode { anode, cathode, .. } => vec![anode, cathode],
        Element::Vcvs { cp, cn, p, n, .. } | Element::Vccs { cp, cn, p, n, .. } => {
            vec![cp, cn, p, n]
        }
        Element::Transformer { p1, n1, p2, n2, .. } => vec![p1, n1, p2, n2],
        _ => Vec::new(),
    }
}

fn signal_terms(e: &Element) -> Vec<&str> {
    match e {
        Element::Comparator { out, inp, inn, .. } => vec![out, inp, inn],
        Element::Sawtooth { out, .. } => vec![out],
        Element::Gain { out, input, .. }
        | Element::Limiter { out, input, .. }
        | Element::Integrator { out, input, .. }
        | Element::Not { out, input, .. } => vec![out, input],
        Element::Summer { out, ins, .. }
        | Element::And { out, ins, .. }
        | Element::Or { out, ins, .. }
        | Element::Nand { out, ins, .. }
        | Element::Nor { out, ins, .. }
        | Element::Xor { out, ins, .. } => {
            let mut v = vec![out.as_str()];
            v.extend(ins.iter().map(|s| s.as_str()));
            v
        }
        Element::SrLatch {
            out,
            out_bar,
            set,
            reset,
            ..
        } => {
            let mut v = vec![out.as_str(), set.as_str(), reset.as_str()];
            if let Some(qb) = out_bar {
                v.push(qb.as_str());
            }
            v
        }
        Element::Deadtime {
            input,
            out_hi,
            out_lo,
            ..
        } => vec![input.as_str(), out_hi.as_str(), out_lo.as_str()],
        Element::Compensator { out, vref, vfb, .. } => {
            vec![out.as_str(), vref.as_str(), vfb.as_str()]
        }
        Element::NetLabel { net, .. } => vec![net.as_str()],
        Element::BodeProbe { num, den, .. } => vec![num.as_str(), den.as_str()],
        Element::PwlSwitch {
            control: crate::model::SwitchControl::Signal { signal, .. },
            ..
        } => {
            vec![signal.as_str()]
        }
        _ => Vec::new(),
    }
}

fn signal_outputs(e: &Element) -> Vec<&str> {
    match e {
        Element::SrLatch { out, out_bar, .. } => {
            let mut names = vec![out.as_str()];
            if let Some(other) = out_bar {
                names.push(other.as_str());
            }
            names
        }
        Element::Deadtime { out_hi, out_lo, .. } => vec![out_hi, out_lo],
        Element::Comparator { out, .. }
        | Element::Sawtooth { out, .. }
        | Element::Gain { out, .. }
        | Element::Limiter { out, .. }
        | Element::Integrator { out, .. }
        | Element::Not { out, .. }
        | Element::Summer { out, .. }
        | Element::And { out, .. }
        | Element::Or { out, .. }
        | Element::Nand { out, .. }
        | Element::Nor { out, .. }
        | Element::Xor { out, .. }
        | Element::Compensator { out, .. } => vec![out],
        _ => Vec::new(),
    }
}

fn pair_of(e: &Element) -> Option<(&str, &str)> {
    match e {
        Element::Resistor { p, n, .. }
        | Element::Capacitor { p, n, .. }
        | Element::Inductor { p, n, .. }
        | Element::Vsource { p, n, .. }
        | Element::Isource { p, n, .. }
        | Element::AcSource { p, n, .. }
        | Element::PwlSwitch { p, n, .. } => Some((p, n)),
        Element::Diode { anode, cathode, .. } => Some((anode, cathode)),
        Element::Vcvs { p, n, .. } | Element::Vccs { p, n, .. } => Some((p, n)),
        _ => None,
    }
}

fn is_voltage_constraint(e: &Element) -> bool {
    match e {
        Element::Vsource { .. } | Element::Vcvs { .. } => true,
        Element::AcSource { source_type, .. } => !source_type.eq_ignore_ascii_case("current"),
        _ => false,
    }
}
fn is_inductor_or_isource(e: &Element) -> bool {
    match e {
        Element::Inductor { .. } | Element::Isource { .. } => true,
        Element::AcSource { source_type, .. } => source_type.eq_ignore_ascii_case("current"),
        _ => false,
    }
}
fn is_dc_conductive(e: &Element) -> bool {
    match e {
        Element::Resistor { .. }
        | Element::Inductor { .. }
        | Element::Vsource { .. }
        | Element::PwlSwitch { .. }
        | Element::Diode { .. }
        | Element::Vcvs { .. } => true,
        Element::AcSource { source_type, .. } => !source_type.eq_ignore_ascii_case("current"),
        _ => false,
    }
}

fn waveform_exprs(wf: &crate::model::Waveform) -> Vec<&NumExpr> {
    match wf {
        crate::model::Waveform::Dc { value } => vec![value],
        crate::model::Waveform::Sin { amplitude, freq, .. } => vec![amplitude, freq],
        crate::model::Waveform::Pulse { period, .. } => vec![period],
        crate::model::Waveform::Pwl { .. } => Vec::new(),
    }
}

fn numeric_exprs(e: &Element) -> Vec<&NumExpr> {
    match e {
        Element::Resistor { r, .. } => vec![r],
        Element::Capacitor { c, esr, esl, .. } => {
            let mut v = vec![c];
            if let Some(e) = esr {
                v.push(e);
            }
            if let Some(e) = esl {
                v.push(e);
            }
            v
        }
        Element::Inductor {
            l, dcr, i_sat, l_sat, ..
        } => {
            let mut v = vec![l];
            if let Some(d) = dcr {
                v.push(d);
            }
            if let Some(x) = i_sat {
                v.push(x);
            }
            if let Some(x) = l_sat {
                v.push(x);
            }
            v
        }
        Element::Diode { vf, ron, roff, .. } => vec![vf, ron, roff],
        Element::PwlSwitch {
            on,
            off,
            control,
            t_rise,
            t_fall,
            c_oss,
            ..
        } => {
            let mut v = vec![&on.r, &off.r];
            if let crate::model::SwitchControl::Clock { freq, duty, .. } = control {
                v.push(freq);
                v.push(duty);
            }
            if let Some(x) = t_rise {
                v.push(x);
            }
            if let Some(x) = t_fall {
                v.push(x);
            }
            if let Some(x) = c_oss {
                v.push(x);
            }
            v
        }
        Element::Vcvs { gain, .. } | Element::Vccs { gain, .. } => vec![gain],
        Element::Transformer {
            n_ratio, lm, lk, dcr, ..
        } => {
            let mut v = vec![n_ratio, lm];
            if let Some(x) = lk {
                v.push(x);
            }
            if let Some(x) = dcr {
                v.push(x);
            }
            v
        }
        Element::Vsource { waveform, .. } | Element::Isource { waveform, .. } => waveform_exprs(waveform),
        Element::Sawtooth { freq, amp, .. } => vec![freq, amp],
        Element::Gain { k, .. } => vec![k],
        Element::Limiter { lo, hi, .. } => vec![lo, hi],
        Element::Integrator { k, .. } => vec![k],
        Element::Deadtime { t_dead, .. } => vec![t_dead],
        Element::Compensator {
            f_ugf,
            f_z1,
            f_p1,
            f_z2,
            f_p2,
            lo,
            hi,
            ..
        } => {
            let mut v = vec![f_ugf, lo, hi];
            if let Some(x) = f_z1 {
                v.push(x);
            }
            if let Some(x) = f_p1 {
                v.push(x);
            }
            if let Some(x) = f_z2 {
                v.push(x);
            }
            if let Some(x) = f_p2 {
                v.push(x);
            }
            v
        }
        _ => Vec::new(),
    }
}

pub fn validate(ir: &CircuitIR) -> Vec<Diagnostic> {
    let mut out: Vec<Diagnostic> = Vec::new();

    if ir.schema_version != "0.1.0" {
        out.push(Diagnostic::error(
            "IR-E000",
            format!("unsupported schemaVersion: {}", ir.schema_version),
        ));
    }

    for (name, v) in &ir.parameters {
        if !v.is_finite() {
            out.push(Diagnostic::error(
                "IR-E009",
                format!("parameter {name} must be finite, got {v}"),
            ));
        }
    }

    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for n in &ir.nodes {
        if !seen.insert(n.as_str()) {
            out.push(Diagnostic::error("IR-E001", format!("duplicate node name: {n}")));
        }
    }
    if !seen.contains(ir.ground.as_str()) {
        out.push(Diagnostic::error(
            "IR-E003",
            format!("ground '{}' is not in nodes", ir.ground),
        ));
    }

    let node_idx: BTreeMap<&str, usize> = ir
        .nodes
        .iter()
        .enumerate()
        .map(|(i, n)| (n.as_str(), i))
        .collect();
    let sig_set: BTreeSet<&str> = ir.signals.iter().map(|s| s.as_str()).collect();

    let mut eid: BTreeSet<&str> = BTreeSet::new();
    for e in &ir.elements {
        if !eid.insert(e.id()) {
            out.push(Diagnostic::error(
                "IR-E012",
                format!("duplicate element id: {}", e.id()),
            ));
        }
    }

    let mut driven = BTreeSet::new();
    for e in &ir.elements {
        for name in signal_outputs(e) {
            let reason = if node_idx.contains_key(name) {
                Some("conflicts with an electrical node")
            } else if !driven.insert(name) {
                Some("has multiple drivers")
            } else {
                None
            };
            if let Some(reason) = reason {
                out.push(
                    Diagnostic::error(
                        "IR-E002",
                        format!("{}: output signal '{}' {}", e.id(), name, reason),
                    )
                    .at(json!({"element": e.id(), "signal": name})),
                );
            }
        }
        for t in node_terms(e) {
            if !node_idx.contains_key(t) {
                out.push(
                    Diagnostic::error("IR-E002", format!("{}: unknown node '{}'", e.id(), t))
                        .at(json!({"element": e.id(), "node": t})),
                );
            }
        }
        for s in signal_terms(e) {
            let is_dev_curr = s
                .strip_prefix("i(")
                .and_then(|x| x.strip_suffix(')'))
                .map(|id| eid.contains(id.trim()))
                .unwrap_or(false);
            if !sig_set.contains(s) && !node_idx.contains_key(s) && !is_dev_curr {
                out.push(Diagnostic::error(
                    "IR-E002",
                    format!("{}: unknown signal '{}'", e.id(), s),
                ));
            }
        }
        if let Element::Transformer {
            id, p1, n1, p2, n2, ..
        } = e
        {
            if p1 == n1 {
                out.push(Diagnostic::error(
                    "IR-E002",
                    format!("{id}: primary self loop on '{p1}'"),
                ));
            }
            if p2 == n2 {
                out.push(Diagnostic::error(
                    "IR-E002",
                    format!("{id}: secondary self loop on '{p2}'"),
                ));
            }
        }
        if let Some((a, b)) = pair_of(e) {
            if a == b {
                out.push(Diagnostic::error(
                    "IR-E002",
                    format!("{}: self loop on node '{}'", e.id(), a),
                ));
            }
        }
    }

    let mut referenced: BTreeSet<&str> = BTreeSet::new();
    for e in &ir.elements {
        for t in node_terms(e) {
            referenced.insert(t);
        }
    }
    for n in &ir.nodes {
        if !referenced.contains(n.as_str()) {
            out.push(Diagnostic::error("IR-E004", format!("orphan node: {n}")));
        }
    }

    if let Some(&gidx) = node_idx.get(ir.ground.as_str()) {
        let mut d = Dsu::new(ir.nodes.len());
        for e in &ir.elements {
            if let Element::Transformer { p1, n1, p2, n2, .. } = e {
                if let (Some(&a), Some(&b)) = (node_idx.get(p1.as_str()), node_idx.get(n1.as_str())) {
                    d.union(a, b);
                }
                if let (Some(&a), Some(&b)) = (node_idx.get(p2.as_str()), node_idx.get(n2.as_str())) {
                    d.union(a, b);
                }
                continue;
            }
            if !is_dc_conductive(e) {
                continue;
            }
            let tt = node_terms(e);
            for w in tt.windows(2) {
                if let (Some(&a), Some(&b)) = (node_idx.get(w[0]), node_idx.get(w[1])) {
                    d.union(a, b);
                }
            }
        }
        let g_root = d.find(gidx);
        let mut groups: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for (i, n) in ir.nodes.iter().enumerate() {
            groups.entry(d.find(i)).or_default().push(n.as_str());
        }
        for (root, names) in groups {
            if root != g_root {
                out.push(
                    Diagnostic::error(
                        "IR-E005",
                        format!(
                            "floating node component (no DC path to ground): {}",
                            names.join(", ")
                        ),
                    )
                    .with_evidence(json!({"nodes": names})),
                );
            }
        }
    }

    {
        let mut d = Dsu::new(ir.nodes.len());
        for e in &ir.elements {
            if !is_voltage_constraint(e) {
                continue;
            }
            if let Some((a, b)) = pair_of(e) {
                if let (Some(&ia), Some(&ib)) = (node_idx.get(a), node_idx.get(b)) {
                    if !d.union(ia, ib) {
                        out.push(
                            Diagnostic::error("IR-E006", format!("voltage source loop involving {}", e.id()))
                                .with_evidence(json!({"elements": [e.id()]})),
                        );
                    }
                }
            }
        }
    }

    {
        let mut d = Dsu::new(ir.nodes.len());
        for e in &ir.elements {
            if is_voltage_constraint(e) {
                if let Some((a, b)) = pair_of(e) {
                    if let (Some(&ia), Some(&ib)) = (node_idx.get(a), node_idx.get(b)) {
                        d.union(ia, ib);
                    }
                }
            }
        }
        for e in &ir.elements {
            if let Element::Capacitor { esr, esl, .. } = e {
                let has_series_z = esr
                    .as_ref()
                    .and_then(|ex| ex.eval(&ir.parameters).ok())
                    .map(|v| v > 0.0)
                    .unwrap_or(false)
                    || esl
                        .as_ref()
                        .and_then(|ex| ex.eval(&ir.parameters).ok())
                        .map(|v| v > 0.0)
                        .unwrap_or(false);
                if has_series_z {
                    continue;
                }
                if let Some((a, b)) = pair_of(e) {
                    if let (Some(&ia), Some(&ib)) = (node_idx.get(a), node_idx.get(b)) {
                        if !d.union(ia, ib) {
                            out.push(
                                Diagnostic::error(
                                    "IR-E007",
                                    format!("capacitor loop (redundant state) involving {}", e.id()),
                                )
                                .with_evidence(json!({"elements": [e.id()]})),
                            );
                        }
                    }
                }
            }
        }
    }

    {
        let mut d = Dsu::new(ir.nodes.len());
        for e in &ir.elements {
            if is_inductor_or_isource(e) {
                continue;
            }
            if let Some((a, b)) = pair_of(e) {
                if let (Some(&ia), Some(&ib)) = (node_idx.get(a), node_idx.get(b)) {
                    d.union(ia, ib);
                }
            }
        }
        let mut cut: Vec<&str> = Vec::new();
        for e in &ir.elements {
            if is_inductor_or_isource(e) {
                if let Some((a, b)) = pair_of(e) {
                    if let (Some(&ia), Some(&ib)) = (node_idx.get(a), node_idx.get(b)) {
                        if d.find(ia) != d.find(ib) {
                            cut.push(e.id());
                        }
                    }
                }
            }
        }
        if !cut.is_empty() {
            out.push(
                Diagnostic::error(
                    "IR-E008",
                    format!("inductor/current-source cutset: {}", cut.join(", ")),
                )
                .with_evidence(json!({"elements": cut})),
            );
        }
    }

    for e in &ir.elements {
        for ex in numeric_exprs(e) {
            if let Err(msg) = ex.eval(&ir.parameters) {
                out.push(Diagnostic::error("IR-E011", format!("{}: {}", e.id(), msg)));
            }
        }
        match e {
            Element::Resistor { id, r, .. } => {
                if let Ok(v) = r.eval(&ir.parameters) {
                    if v <= 0.0 {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: r must be > 0")));
                    }
                }
            }
            Element::Capacitor {
                id, c, esr, esl, ic, ..
            } => {
                if !ic.is_finite() {
                    out.push(Diagnostic::error("IR-E009", format!("{id}: ic must be finite")));
                }
                if let Ok(v) = c.eval(&ir.parameters) {
                    if v <= 0.0 {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: c must be > 0")));
                    }
                }
                if let Some(ex) = esr {
                    if let Ok(v) = ex.eval(&ir.parameters) {
                        if v < 0.0 {
                            out.push(Diagnostic::error("IR-E009", format!("{id}: esr must be >= 0")));
                        }
                    }
                }
                if let Some(ex) = esl {
                    if let Ok(v) = ex.eval(&ir.parameters) {
                        if v < 0.0 {
                            out.push(Diagnostic::error("IR-E009", format!("{id}: esl must be >= 0")));
                        }
                    }
                }
            }
            Element::Inductor { id, l, dcr, ic, .. } => {
                if !ic.is_finite() {
                    out.push(Diagnostic::error("IR-E009", format!("{id}: ic must be finite")));
                }
                if let Ok(v) = l.eval(&ir.parameters) {
                    if v <= 0.0 {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: l must be > 0")));
                    }
                }
                if let Some(ex) = dcr {
                    if let Ok(v) = ex.eval(&ir.parameters) {
                        if v < 0.0 {
                            out.push(Diagnostic::error("IR-E009", format!("{id}: dcr must be >= 0")));
                        }
                    }
                }
            }
            Element::Transformer {
                id,
                n_ratio,
                lm,
                lk,
                dcr,
                ic,
                ..
            } => {
                if !ic.is_finite() {
                    out.push(Diagnostic::error("IR-E009", format!("{id}: ic must be finite")));
                }
                if let Ok(v) = n_ratio.eval(&ir.parameters) {
                    if v <= 0.0 {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: n_ratio must be > 0")));
                    }
                }
                if let Ok(v) = lm.eval(&ir.parameters) {
                    if v <= 0.0 {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: lm must be > 0")));
                    }
                }
                if let Some(ex) = lk {
                    if let Ok(v) = ex.eval(&ir.parameters) {
                        if v < 0.0 {
                            out.push(Diagnostic::error("IR-E009", format!("{id}: lk must be >= 0")));
                        }
                    }
                }
                if let Some(ex) = dcr {
                    if let Ok(v) = ex.eval(&ir.parameters) {
                        if v < 0.0 {
                            out.push(Diagnostic::error("IR-E009", format!("{id}: dcr must be >= 0")));
                        }
                    }
                }
            }
            Element::Deadtime { id, t_dead, .. } => {
                if let Ok(v) = t_dead.eval(&ir.parameters) {
                    if v < 0.0 {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: t_dead must be >= 0")));
                    }
                }
            }
            Element::Compensator {
                id,
                comp_type,
                f_ugf,
                f_z1,
                f_p1,
                f_z2,
                f_p2,
                lo,
                hi,
                ic,
                ..
            } => {
                if !matches!(comp_type.as_str(), "type1" | "type2" | "type3") {
                    out.push(Diagnostic::error(
                        "IR-E009",
                        format!("{id}: comp_type must be type1, type2, or type3"),
                    ));
                }
                if let Ok(v) = f_ugf.eval(&ir.parameters) {
                    if v <= 0.0 {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: f_ugf must be > 0")));
                    }
                }
                for (name, opt) in [("f_z1", f_z1), ("f_p1", f_p1), ("f_z2", f_z2), ("f_p2", f_p2)] {
                    if let Some(ex) = opt {
                        if let Ok(v) = ex.eval(&ir.parameters) {
                            if v <= 0.0 {
                                out.push(Diagnostic::error("IR-E009", format!("{id}: {name} must be > 0")));
                            }
                        }
                    }
                }
                if let (Ok(lo_v), Ok(hi_v)) = (lo.eval(&ir.parameters), hi.eval(&ir.parameters)) {
                    if lo_v > hi_v {
                        out.push(Diagnostic::error(
                            "IR-E009",
                            format!("{id}: compensator lo ({lo_v}) must be <= hi ({hi_v})"),
                        ));
                    }
                }
                if !ic.is_finite() {
                    out.push(Diagnostic::error("IR-E009", format!("{id}: ic must be finite")));
                }
            }
            Element::Diode { id, ron, roff, .. } => {
                if let Ok(v) = ron.eval(&ir.parameters) {
                    if !(v > 0.0) {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: ron must be > 0")));
                    }
                }
                if let Ok(v) = roff.eval(&ir.parameters) {
                    if !(v > 0.0) {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: roff must be > 0")));
                    }
                }
            }
            Element::PwlSwitch {
                id, on, off, control, ..
            } => {
                if let Ok(v) = on.r.eval(&ir.parameters) {
                    if !(v > 0.0) {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: on.r must be > 0")));
                    }
                }
                if let Ok(v) = off.r.eval(&ir.parameters) {
                    if !(v > 0.0) {
                        out.push(Diagnostic::error("IR-E009", format!("{id}: off.r must be > 0")));
                    }
                }
                if let crate::model::SwitchControl::Clock {
                    duty,
                    freq,
                    phase_deg,
                } = control
                {
                    if let Ok(v) = duty.eval(&ir.parameters) {
                        if !(v > 0.0 && v < 1.0) {
                            out.push(Diagnostic::error(
                                "IR-E009",
                                format!("{id}: clock duty must be in (0,1)"),
                            ));
                        }
                    }
                    if let Ok(v) = freq.eval(&ir.parameters) {
                        if !(v > 0.0) {
                            out.push(Diagnostic::error(
                                "IR-E009",
                                format!("{id}: clock freq must be > 0"),
                            ));
                        }
                    }
                    if !phase_deg.is_finite() {
                        out.push(Diagnostic::error(
                            "IR-E009",
                            format!("{id}: clock phaseDeg must be finite"),
                        ));
                    }
                }
                if let crate::model::SwitchControl::Signal { vth, .. } = control {
                    if !vth.is_finite() {
                        out.push(Diagnostic::error(
                            "IR-E009",
                            format!("{id}: switch vth must be finite"),
                        ));
                    }
                }
            }
            Element::Limiter { id, lo, hi, .. } => {
                if let (Ok(lo_v), Ok(hi_v)) = (lo.eval(&ir.parameters), hi.eval(&ir.parameters)) {
                    if lo_v > hi_v {
                        out.push(Diagnostic::error(
                            "IR-E009",
                            format!("{id}: limiter lo ({lo_v}) must be <= hi ({hi_v})"),
                        ));
                    }
                }
            }
            Element::Integrator { id, ic, .. } => {
                if !ic.is_finite() {
                    out.push(Diagnostic::error("IR-E009", format!("{id}: ic must be finite")));
                }
            }
            Element::Comparator {
                id, voh, vol, hyst, ..
            } => {
                if !voh.is_finite() || !vol.is_finite() || !hyst.is_finite() {
                    out.push(Diagnostic::error(
                        "IR-E009",
                        format!("{id}: comparator voh/vol/hyst must be finite"),
                    ));
                }
            }
            Element::Sawtooth {
                id,
                offset,
                phase_deg,
                ..
            } => {
                if !offset.is_finite() || !phase_deg.is_finite() {
                    out.push(Diagnostic::error(
                        "IR-E009",
                        format!("{id}: sawtooth offset/phaseDeg must be finite"),
                    ));
                }
            }
            Element::Vsource { id, waveform, .. } | Element::Isource { id, waveform, .. } => {
                validate_waveform_f64(id, waveform, &mut out);
            }
            _ => {}
        }
    }

    for a in &ir.analyses {
        if let Analysis::Transient(t) = a {
            if !t.t_end.is_finite()
                || !t.t_start.is_finite()
                || !t.h_init.is_finite()
                || !t.h_min.is_finite()
                || !t.h_max.is_finite()
            {
                out.push(Diagnostic::error(
                    "IR-E010",
                    "transient tStart/tEnd/hInit/hMin/hMax must be finite",
                ));
            }
            if t.t_end <= 0.0 {
                out.push(Diagnostic::error("IR-E010", "transient.tEnd must be > 0"));
            }
            if t.h_min <= 0.0 || t.h_max <= 0.0 {
                out.push(Diagnostic::error("IR-E010", "transient.hMin/hMax must be > 0"));
            }
            if t.h_min > t.h_max {
                out.push(Diagnostic::error("IR-E010", "transient.hMin > hMax"));
            }
            if t.t_end < t.h_min {
                out.push(Diagnostic::error("IR-E010", "transient.tEnd < hMin"));
            }
            if t.h_init <= 0.0 {
                out.push(Diagnostic::error("IR-E010", "transient.hInit must be > 0"));
            }
            if t.metrics_window_cycles == 0 {
                out.push(Diagnostic::error(
                    "IR-E010",
                    "transient.metricsWindowCycles must be >= 1",
                ));
            }
        }
    }

    out
}

fn validate_waveform_f64(id: &str, wf: &crate::model::Waveform, out: &mut Vec<Diagnostic>) {
    match wf {
        crate::model::Waveform::Pwl { points, .. } => {
            for p in points {
                if !p.x.is_finite() || !p.y.is_finite() {
                    out.push(Diagnostic::error(
                        "IR-E009",
                        format!("{id}: PWL point must be finite"),
                    ));
                    break;
                }
            }
        }
        crate::model::Waveform::Sin {
            offset, phase_deg, ..
        } => {
            if !offset.is_finite() || !phase_deg.is_finite() {
                out.push(Diagnostic::error(
                    "IR-E009",
                    format!("{id}: sin offset/phaseDeg must be finite"),
                ));
            }
        }
        crate::model::Waveform::Pulse {
            v1,
            v2,
            delay,
            rise,
            fall,
            width,
            ..
        } => {
            if ![v1, v2, delay, rise, fall, width].iter().all(|v| v.is_finite()) {
                out.push(Diagnostic::error(
                    "IR-E009",
                    format!("{id}: pulse parameters must be finite"),
                ));
            }
        }
        crate::model::Waveform::Dc { .. } => {}
    }
}
