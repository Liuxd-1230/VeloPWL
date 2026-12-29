//! Actionable metrics for transient waveforms (M1).

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub t: f64,
    pub vout: f64,
    pub il: f64,
    pub iin: f64,
}

#[derive(Clone, Debug, Default)]
pub struct Metrics {
    pub mode: String,
    pub vout_avg: f64,
    pub vout_ripple_pp: f64,
    pub il_peak: f64,
    pub il_valley: f64,
}

fn trap_avg(ts: &[f64], ys: &[f64]) -> f64 {
    if ts.len() < 2 {
        return if ys.is_empty() { 0.0 } else { ys[0] };
    }
    let mut a = 0.0;
    for i in 0..ts.len() - 1 {
        a += 0.5 * (ys[i] + ys[i + 1]) * (ts[i + 1] - ts[i]);
    }
    a / (ts[ts.len() - 1] - ts[0])
}

/// Metrics use only the last N complete switching periods.
pub fn compute(samples: &[Sample], period: Option<f64>, cycles: u32) -> Metrics {
    if samples.is_empty() {
        return Metrics::default();
    }
    let end = samples[samples.len() - 1].t;
    let w = period.map(|p| p * cycles as f64).unwrap_or(0.0);
    let start = end - w;
    let mut s: Vec<&Sample> = samples.iter().filter(|s| s.t >= start - 1e-18).collect();
    if s.len() < 2 {
        s = samples.iter().collect();
    }
    let ts: Vec<f64> = s.iter().map(|x| x.t).collect();
    let vs: Vec<f64> = s.iter().map(|x| x.vout).collect();
    let ils: Vec<f64> = s.iter().map(|x| x.il).collect();
    let mut vmax = f64::NEG_INFINITY;
    let mut vmin = f64::INFINITY;
    let mut ipk = f64::NEG_INFINITY;
    let mut ivl = f64::INFINITY;
    for &v in &vs {
        vmax = vmax.max(v);
        vmin = vmin.min(v);
    }
    for &i in &ils {
        ipk = ipk.max(i);
        ivl = ivl.min(i);
    }
    let mode = if ivl <= 1.0e-4 * ipk.abs().max(1e-12) {
        "DCM"
    } else {
        "CCM"
    }
    .to_string();
    Metrics {
        mode,
        vout_avg: trap_avg(&ts, &vs),
        vout_ripple_pp: vmax - vmin,
        il_peak: ipk,
        il_valley: ivl,
    }
}
