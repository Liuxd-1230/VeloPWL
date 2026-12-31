//! CircuitIR 0.1.0 — the single source of truth for VeloPWL circuits.

use crate::params::NumExpr;
use crate::pwl::PwlPoint;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Meta {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub tags: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ElementLayout {
    /// Keep this part in place during automatic layout and Agent edits.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub x: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub y: Option<f64>,
    /// Clockwise rotation in degrees (0, 90, 180, 270)
    #[serde(default)]
    pub rot: i32,
    #[serde(default)]
    pub flip_x: bool,
    #[serde(default)]
    pub flip_y: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SubcircuitGroup {
    pub id: String,
    pub name: String,
    pub members: Vec<String>,
    #[serde(default)]
    pub collapsed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SchematicRegion {
    pub id: String,
    pub name: String,
    pub members: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CircuitIR {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<SchematicRegion>,
    pub schema_version: String,
    #[serde(default)]
    pub meta: Meta,
    #[serde(default)]
    pub parameters: BTreeMap<String, f64>,
    pub nodes: Vec<String>,
    pub ground: String,
    #[serde(default)]
    pub signals: Vec<String>,
    pub elements: Vec<Element>,
    pub analyses: Vec<Analysis>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub layout: BTreeMap<String, ElementLayout>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub wire_offsets: BTreeMap<String, f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub groups: Vec<SubcircuitGroup>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct OnOff {
    pub r: NumExpr,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum Waveform {
    Dc {
        value: NumExpr,
    },
    Pwl {
        points: Vec<PwlPoint>,
        #[serde(default)]
        repeat: bool,
    },
    Sin {
        #[serde(default)]
        offset: f64,
        amplitude: NumExpr,
        freq: NumExpr,
        #[serde(default)]
        phase_deg: f64,
    },
    Pulse {
        v1: f64,
        v2: f64,
        #[serde(default)]
        delay: f64,
        #[serde(default)]
        rise: f64,
        #[serde(default)]
        fall: f64,
        #[serde(default)]
        width: f64,
        period: NumExpr,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", rename_all_fields = "camelCase")]
pub enum SwitchControl {
    Clock {
        freq: NumExpr,
        duty: NumExpr,
        #[serde(default)]
        phase_deg: f64,
    },
    Signal {
        signal: String,
        vth: f64,
    },
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Element {
    Resistor {
        id: String,
        p: String,
        n: String,
        r: NumExpr,
    },
    Capacitor {
        id: String,
        p: String,
        n: String,
        c: NumExpr,
        #[serde(default)]
        ic: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        esr: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        esl: Option<NumExpr>,
    },
    Inductor {
        id: String,
        p: String,
        n: String,
        l: NumExpr,
        #[serde(default)]
        ic: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dcr: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        i_sat: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        l_sat: Option<NumExpr>,
    },
    Vsource {
        id: String,
        p: String,
        n: String,
        waveform: Waveform,
    },
    Isource {
        id: String,
        p: String,
        n: String,
        waveform: Waveform,
    },
    Diode {
        id: String,
        anode: String,
        cathode: String,
        vf: NumExpr,
        ron: NumExpr,
        roff: NumExpr,
    },
    PwlSwitch {
        id: String,
        p: String,
        n: String,
        on: OnOff,
        off: OnOff,
        control: SwitchControl,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        t_rise: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        t_fall: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        c_oss: Option<NumExpr>,
    },
    Vcvs {
        id: String,
        cp: String,
        cn: String,
        p: String,
        n: String,
        gain: NumExpr,
    },
    Vccs {
        id: String,
        cp: String,
        cn: String,
        p: String,
        n: String,
        gain: NumExpr,
    },
    Transformer {
        id: String,
        p1: String,
        n1: String,
        p2: String,
        n2: String,
        n_ratio: NumExpr,
        lm: NumExpr,
        #[serde(default)]
        ic: f64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lk: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        dcr: Option<NumExpr>,
    },
    Comparator {
        id: String,
        out: String,
        inp: String,
        inn: String,
        voh: f64,
        vol: f64,
        #[serde(default)]
        hyst: f64,
    },
    Sawtooth {
        id: String,
        out: String,
        freq: NumExpr,
        amp: NumExpr,
        #[serde(default)]
        offset: f64,
        #[serde(default)]
        phase_deg: f64,
    },
    Gain {
        id: String,
        out: String,
        #[serde(rename = "in")]
        input: String,
        k: NumExpr,
    },
    Limiter {
        id: String,
        out: String,
        #[serde(rename = "in")]
        input: String,
        lo: NumExpr,
        hi: NumExpr,
    },
    Integrator {
        id: String,
        out: String,
        #[serde(rename = "in")]
        input: String,
        k: NumExpr,
        #[serde(default)]
        ic: f64,
    },
    Summer {
        id: String,
        out: String,
        ins: Vec<String>,
        weights: Vec<f64>,
    },
    And {
        id: String,
        out: String,
        ins: Vec<String>,
        #[serde(default = "default_logic_vth")]
        vth: f64,
        #[serde(default = "default_logic_voh")]
        voh: f64,
        #[serde(default)]
        vol: f64,
    },
    Or {
        id: String,
        out: String,
        ins: Vec<String>,
        #[serde(default = "default_logic_vth")]
        vth: f64,
        #[serde(default = "default_logic_voh")]
        voh: f64,
        #[serde(default)]
        vol: f64,
    },
    Nand {
        id: String,
        out: String,
        ins: Vec<String>,
        #[serde(default = "default_logic_vth")]
        vth: f64,
        #[serde(default = "default_logic_voh")]
        voh: f64,
        #[serde(default)]
        vol: f64,
    },
    Nor {
        id: String,
        out: String,
        ins: Vec<String>,
        #[serde(default = "default_logic_vth")]
        vth: f64,
        #[serde(default = "default_logic_voh")]
        voh: f64,
        #[serde(default)]
        vol: f64,
    },
    Xor {
        id: String,
        out: String,
        ins: Vec<String>,
        #[serde(default = "default_logic_vth")]
        vth: f64,
        #[serde(default = "default_logic_voh")]
        voh: f64,
        #[serde(default)]
        vol: f64,
    },
    Not {
        id: String,
        out: String,
        #[serde(rename = "in")]
        input: String,
        #[serde(default = "default_logic_vth")]
        vth: f64,
        #[serde(default = "default_logic_voh")]
        voh: f64,
        #[serde(default)]
        vol: f64,
    },
    SrLatch {
        id: String,
        out: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        out_bar: Option<String>,
        set: String,
        reset: String,
        #[serde(default = "default_logic_vth")]
        vth: f64,
        #[serde(default = "default_logic_voh")]
        voh: f64,
        #[serde(default)]
        vol: f64,
        #[serde(default)]
        init_high: bool,
        /// Optional minimum reset hold time, in seconds. Zero preserves ideal SR behavior.
        #[serde(default, alias = "minOffTime")]
        min_off_time: f64,
    },
    Deadtime {
        id: String,
        #[serde(rename = "in")]
        input: String,
        out_hi: String,
        out_lo: String,
        t_dead: NumExpr,
        #[serde(default = "default_logic_vth")]
        vth: f64,
        #[serde(default = "default_logic_voh")]
        voh: f64,
        #[serde(default)]
        vol: f64,
    },
    Compensator {
        id: String,
        out: String,
        vref: String,
        vfb: String,
        #[serde(default = "default_comp_type")]
        comp_type: String,
        f_ugf: NumExpr,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        f_z1: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        f_p1: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        f_z2: Option<NumExpr>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        f_p2: Option<NumExpr>,
        #[serde(default = "default_comp_lo")]
        lo: NumExpr,
        #[serde(default = "default_comp_hi")]
        hi: NumExpr,
        #[serde(default)]
        ic: f64,
        #[serde(default = "default_r1_ref")]
        r1_ref: f64,
    },
    /// Named schematic net label / global power port ("label" | "vcc" | "gnd" | "in" | "out").
    /// Connects electrically by shared net name without drawing long cross-canvas wires.
    NetLabel {
        id: String,
        net: String,
        #[serde(default = "default_net_label_role")]
        role: String,
    },
    /// Small-signal AC injection source (0 V ideal short for "voltage" or 0 A open for "current"
    /// during large-signal Transient/POP; perturbed during AC/Bode sweep).
    /// Matches SIMPLIS `AC_SOURCE` for Middlebrook series loop injection, Gvg, and Zout.
    AcSource {
        id: String,
        p: String,
        n: String,
        #[serde(default = "default_ac_source_type")]
        source_type: String,
        #[serde(default = "default_one_f64")]
        ac_mag: f64,
        #[serde(default)]
        ac_phase_deg: f64,
    },
    /// Dual-terminal differential Bode plot probe (matches SIMPLIS `BODE_PROBE2`).
    /// Measures exact loop gain T(jw) = -V(num) / V(den) across a series `AcSource`
    /// with zero circuit loading.
    BodeProbe {
        id: String,
        num: String,
        den: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        source: Option<String>,
    },
}

pub fn default_ac_source_type() -> String {
    "voltage".to_string()
}

pub fn default_one_f64() -> f64 {
    1.0
}

pub fn default_net_label_role() -> String {
    "label".to_string()
}

pub fn default_logic_vth() -> f64 {
    0.5
}
pub fn default_logic_voh() -> f64 {
    1.0
}
pub fn default_comp_type() -> String {
    "type2".to_string()
}
pub fn default_comp_lo() -> NumExpr {
    NumExpr::Number(0.05)
}
pub fn default_comp_hi() -> NumExpr {
    NumExpr::Number(0.9)
}
pub fn default_r1_ref() -> f64 {
    10_000.0
}
pub fn default_h_init() -> f64 {
    1.0e-9
}
pub fn default_h_min() -> f64 {
    1.0e-12
}
pub fn default_h_max() -> f64 {
    2.0e-8
}
pub fn default_metrics_window_cycles() -> u32 {
    4
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TransientAnalysis {
    #[serde(default)]
    pub id: String,
    pub t_end: f64,
    #[serde(default)]
    pub t_start: f64,
    #[serde(default = "default_h_init")]
    pub h_init: f64,
    #[serde(default = "default_h_min")]
    pub h_min: f64,
    #[serde(default = "default_h_max")]
    pub h_max: f64,
    #[serde(default = "default_metrics_window_cycles")]
    pub metrics_window_cycles: u32,
    #[serde(default)]
    pub probes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PopAnalysis {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub period: f64,
    #[serde(default)]
    pub max_iter: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AcAnalysis {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub f_start: f64,
    #[serde(default)]
    pub f_stop: f64,
    #[serde(default)]
    pub points_per_decade: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Analysis {
    Transient(TransientAnalysis),
    Pop(PopAnalysis),
    Ac(AcAnalysis),
}

impl Element {
    pub fn id(&self) -> &str {
        match self {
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
            | Element::Comparator { id, .. }
            | Element::Sawtooth { id, .. }
            | Element::Gain { id, .. }
            | Element::Limiter { id, .. }
            | Element::Integrator { id, .. }
            | Element::Summer { id, .. }
            | Element::And { id, .. }
            | Element::Or { id, .. }
            | Element::Nand { id, .. }
            | Element::Nor { id, .. }
            | Element::Xor { id, .. }
            | Element::Not { id, .. }
            | Element::SrLatch { id, .. }
            | Element::Deadtime { id, .. }
            | Element::Compensator { id, .. }
            | Element::NetLabel { id, .. }
            | Element::AcSource { id, .. }
            | Element::BodeProbe { id, .. } => id,
        }
    }
}
