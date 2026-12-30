//! Datasheet-to-PWL deterministic fitting (M3-b).

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use velopwl_ir::{Diagnostic, Element, NumExpr, OnOff, SwitchControl};

fn d_roff() -> f64 {
    1.0e7
}
fn d_ir() -> f64 {
    1.0
}
fn d_vr() -> f64 {
    100.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum DatasheetSpec {
    Mosfet {
        id: String,
        p: String,
        n: String,
        rds_on_ohm: f64,
        #[serde(default = "d_roff")]
        r_off_ohm: f64,
        #[serde(default)]
        v_ds_max: f64,
        #[serde(default)]
        i_d_max: f64,
        #[serde(default)]
        body_diode_vf: Option<f64>,
        #[serde(default)]
        body_diode_ron: Option<f64>,
        control: SwitchControl,
    },
    Diode {
        id: String,
        anode: String,
        cathode: String,
        vf_v: f64,
        if_test_a: f64,
        #[serde(default)]
        rd_ohm: Option<f64>,
        #[serde(default = "d_ir")]
        ir_leak_ua: f64,
        #[serde(default = "d_vr")]
        vr_test_v: f64,
    },
}

#[derive(Debug, Clone)]
pub struct DatasheetFit {
    pub ok: bool,
    pub elements: Vec<Element>,
    pub metadata: Value,
    pub diagnostics: Vec<Diagnostic>,
}

pub fn fit_datasheet(spec: &DatasheetSpec) -> DatasheetFit {
    match spec {
        DatasheetSpec::Mosfet {
            id,
            p,
            n,
            rds_on_ohm,
            r_off_ohm,
            v_ds_max,
            i_d_max,
            body_diode_vf,
            body_diode_ron,
            control,
        } => {
            let mut el = vec![Element::PwlSwitch {
                id: id.clone(),
                p: p.clone(),
                n: n.clone(),
                on: OnOff {
                    r: NumExpr::Number(*rds_on_ohm),
                },
                off: OnOff {
                    r: NumExpr::Number(*r_off_ohm),
                },
                control: control.clone(),
                t_rise: None,
                t_fall: None,
                c_oss: None,
            }];
            if let Some(vf) = body_diode_vf {
                let ron = body_diode_ron.unwrap_or(*rds_on_ohm);
                el.push(Element::Diode {
                    id: format!("{}_BODY", id),
                    anode: n.clone(),
                    cathode: p.clone(),
                    vf: NumExpr::Number(*vf),
                    ron: NumExpr::Number(ron),
                    roff: NumExpr::Number(1e8),
                });
            }
            DatasheetFit {
                ok: true,
                elements: el,
                metadata: json!({"kind":"mosfet","id":id,"v_ds_max":v_ds_max,"i_d_max":i_d_max,
                    "stress":{"vds_max":v_ds_max,"id_max":i_d_max},"rds_on_ohm":rds_on_ohm,"r_off_ohm":r_off_ohm,
                    "has_body_diode":body_diode_vf.is_some()}),
                diagnostics: vec![],
            }
        }
        DatasheetSpec::Diode {
            id,
            anode,
            cathode,
            vf_v,
            if_test_a,
            rd_ohm,
            ir_leak_ua,
            vr_test_v,
        } => {
            let rd = rd_ohm.unwrap_or_else(|| (0.25 * vf_v / if_test_a).max(1e-3));
            let roff = if *ir_leak_ua > 0.0 {
                vr_test_v / (ir_leak_ua * 1e-6)
            } else {
                1e8
            };
            let roff = if roff > 0.0 { roff } else { 1e8 };
            DatasheetFit {
                ok: true,
                elements: vec![Element::Diode {
                    id: id.clone(),
                    anode: anode.clone(),
                    cathode: cathode.clone(),
                    vf: NumExpr::Number(*vf_v),
                    ron: NumExpr::Number(rd),
                    roff: NumExpr::Number(roff),
                }],
                metadata: json!({"kind":"diode","id":id,"vf_v":vf_v,"if_test_a":if_test_a,"rd_ohm":rd,
                    "rd_source": if rd_ohm.is_some(){"given"}else{"derived: 0.25*vf/if"},"roff_ohm":roff,
                    "ir_leak_ua":ir_leak_ua,"vr_test_v":vr_test_v}),
                diagnostics: vec![],
            }
        }
    }
}
