pub mod compensator;
use compensator::{AcPoint, CompensatorSpec};
// Waveform calculations shared by native tests and the WebAssembly workbench.
mod math;
mod spectrum;

use serde::Deserialize;
use serde_json::{json, Value};
use std::collections::BTreeMap;

#[derive(Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum Request {
    Bom {
        spec: CompensatorSpec,
    },
    Design {
        kind: String,
        points: Vec<AcPoint>,
        fc: f64,
        pm: f64,
        r1: f64,
    },
    Plant {
        points: Vec<AcPoint>,
        existing: Option<CompensatorSpec>,
    },
    Predict {
        spec: CompensatorSpec,
        points: Vec<AcPoint>,
    },
    Math {
        expr: String,
        t: Vec<f64>,
        series: BTreeMap<String, Vec<f64>>,
    },
    Fft {
        t: Vec<f64>,
        y: Vec<f64>,
        n: usize,
    },
    Histogram {
        values: Vec<f64>,
        bins: usize,
    },
}

pub fn evaluate(bytes: &[u8]) -> Result<Value, String> {
    match serde_json::from_slice(bytes).map_err(|e| e.to_string())? {
        Request::Bom { spec } => Ok(json!(compensator::synthesize_rc_bom(&spec))),
        Request::Design {
            kind,
            points,
            fc,
            pm,
            r1,
        } => Ok(json!(
            compensator::design_k_factor(&kind, &points, fc, pm, r1).spec
        )),
        Request::Plant { points, existing } => Ok(json!(compensator::recover(points, existing.as_ref()))),
        Request::Predict { spec, points } => {
            let (fc, pm, gm) = compensator::predict_loop_margins(&spec, &points);
            let mut mag = Vec::new();
            let mut phase = Vec::new();
            let mut loop_mag = Vec::new();
            let mut loop_phase = Vec::new();
            for point in points {
                let (_, _, m, p) = compensator::eval_compensator_freq(&spec, point.freq_hz);
                mag.push(m);
                phase.push(p);
                loop_mag.push(point.mag_db + m);
                loop_phase.push(point.phase_deg + p);
            }
            Ok(
                json!({"fcHz":fc,"phaseMarginDeg":pm,"gainMarginDb":gm,"loopMagDb":loop_mag,
                "loopPhaseDeg":loop_phase,"compMagDb":mag,"compPhaseDeg":phase}),
            )
        }
        Request::Math { expr, t, series } => {
            math::evaluate(&expr, &t, &series).map(|values| json!({"values":values,"error":null}))
        }
        Request::Fft { t, y, n } => Ok(spectrum::fft(&t, &y, n)),
        Request::Histogram { values, bins } => {
            if values.is_empty() {
                return Ok(json!([]));
            }
            let min = values.iter().copied().fold(f64::INFINITY, f64::min);
            let max = values.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let count = if max == min { 1 } else { bins.clamp(1, 64) };
            let width = (max - min) / count as f64;
            let mut buckets = vec![0usize; count];
            for v in values {
                let i = if width > 0.0 {
                    ((v - min) / width) as usize
                } else {
                    0
                };
                buckets[i.min(count - 1)] += 1;
            }
            Ok(Value::Array(
                buckets
                    .into_iter()
                    .enumerate()
                    .map(|(i, n)| json!({"low":min+i as f64*width,"high":min+(i+1) as f64*width,"count":n}))
                    .collect(),
            ))
        }
    }
}

// One synchronous call at a time. JS obtains a fresh memory view after every
// allocation, and copies the output before the next invocation reuses the buffer.
#[cfg(target_arch = "wasm32")]
mod bridge {
    use super::*;
    use std::cell::RefCell;
    thread_local! {static BUFFER:RefCell<Vec<u8>>=const{RefCell::new(Vec::new())};}
    #[no_mangle]
    pub extern "C" fn prepare(n: usize) -> *mut u8 {
        BUFFER.with(|b| {
            let mut b = b.borrow_mut();
            b.resize(n, 0);
            b.as_mut_ptr()
        })
    }
    #[no_mangle]
    pub extern "C" fn run() -> usize {
        BUFFER.with(|b| {
            let mut b = b.borrow_mut();
            let result = evaluate(&b).unwrap_or_else(|error| json!({"error":error,"values":null}));
            *b = result.to_string().into_bytes();
            b.len()
        })
    }
    #[no_mangle]
    pub extern "C" fn output() -> *const u8 {
        BUFFER.with(|b| b.borrow().as_ptr())
    }
}

#[test]
fn histogram_includes_both_endpoints() {
    let result = evaluate(br#"{"op":"histogram","values":[1,2,3,4],"bins":2}"#).unwrap();
    assert_eq!(result[0]["count"], 2);
    assert_eq!(result[1]["count"], 2);
}
