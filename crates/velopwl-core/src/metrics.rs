//! Actionable metrics for transient and POP waveforms (M1 + M5 power/efficiency).

#[derive(Clone, Copy, Debug)]
pub struct Sample {
    pub t: f64,
    pub vout: f64,
    pub il: f64,
    pub iin: f64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PowerSample {
    pub t: f64,
    pub p_in: f64,
    pub p_out: f64,
    pub p_sw: f64,
    pub p_diode: f64,
    pub p_r_other: f64,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct LossBreakdown {
    pub switch_cond_w: f64,
    pub switch_sw_w: f64,
    pub diode_cond_w: f64,
    pub resistor_other_w: f64,
}

#[derive(Clone, Debug, Default, serde::Serialize)]
pub struct Metrics {
    pub mode: String,
    pub vout_avg: f64,
    pub vout_ripple_pp: f64,
    pub il_peak: f64,
    pub il_valley: f64,
    pub il_rms: f64,
    pub vout_min: f64,
    pub vout_max: f64,
    pub p_in_w: f64,
    pub p_out_w: f64,
    pub p_loss_w: f64,
    pub efficiency_pct: f64,
    pub efficiency_valid: bool,
    pub window_status: String,
    pub loss_breakdown: LossBreakdown,
}

fn trap_avg(ts: &[f64], ys: &[f64]) -> f64 {
    if ts.len() < 2 {
        return if ys.is_empty() { 0.0 } else { ys[0] };
    }
    let dt_tot = ts[ts.len() - 1] - ts[0];
    if dt_tot <= 0.0 {
        return ys[0];
    }
    let mut a = 0.0;
    for i in 0..ts.len() - 1 {
        a += 0.5 * (ys[i] + ys[i + 1]) * (ts[i + 1] - ts[i]);
    }
    a / dt_tot
}

fn trap_rms(ts: &[f64], ys: &[f64]) -> f64 {
    let sq: Vec<f64> = ys.iter().map(|v| v * v).collect();
    trap_avg(ts, &sq).max(0.0).sqrt()
}

/// Metrics use only the last N complete switching periods.
pub fn compute(samples: &[Sample], period: Option<f64>, cycles: u32) -> Metrics {
    compute_with_power(samples, &[], period, cycles)
}

/// Metrics including power, efficiency, loss breakdown, RMS inductor current, and min/max bounds.
pub fn compute_with_power(
    samples: &[Sample],
    power_samples: &[PowerSample],
    period: Option<f64>,
    cycles: u32,
) -> Metrics {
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

    let (p_in_w, p_out_w, loss_breakdown) = if power_samples.len() >= 2 {
        let mut ps: Vec<&PowerSample> = power_samples
            .iter()
            .filter(|p| p.t >= start - 1e-18)
            .collect();
        if ps.len() < 2 {
            ps = power_samples.iter().collect();
        }
        let pts: Vec<f64> = ps.iter().map(|x| x.t).collect();
        let pin = trap_avg(&pts, &ps.iter().map(|x| x.p_in).collect::<Vec<_>>());
        let pout = trap_avg(&pts, &ps.iter().map(|x| x.p_out).collect::<Vec<_>>());
        let psw = trap_avg(&pts, &ps.iter().map(|x| x.p_sw).collect::<Vec<_>>());
        let pd = trap_avg(&pts, &ps.iter().map(|x| x.p_diode).collect::<Vec<_>>());
        let pr = trap_avg(&pts, &ps.iter().map(|x| x.p_r_other).collect::<Vec<_>>());
        (
            pin,
            pout,
            LossBreakdown {
                switch_cond_w: psw,
                switch_sw_w: 0.0,
                diode_cond_w: pd,
                resistor_other_w: pr,
            },
        )
    } else {
        (0.0, 0.0, LossBreakdown::default())
    };

    let p_loss_w = (p_in_w - p_out_w).max(0.0);
    let sim_span = samples
        .last()
        .zip(samples.first())
        .map(|(l, f)| (l.t - f.t).max(0.0))
        .unwrap_or(0.0);
    let (efficiency_valid, window_status, efficiency_pct) = if period.is_none() {
        (false, "no_switching".to_string(), 0.0)
    } else if sim_span < period.unwrap() * 0.99 {
        // Total simulation span is shorter than 1 full switching cycle (cold-start transient)
        (false, "insufficient_cycles".to_string(), 0.0)
    } else if p_out_w > p_in_w * 1.005 + 1e-6 {
        // Output power exceeds input power -> stored L/C energy discharging, not periodic steady-state!
        (false, "transient_discharge".to_string(), 0.0)
    } else if p_in_w > 1e-12 {
        (true, "steady_state".to_string(), (p_out_w / p_in_w * 100.0).clamp(0.0, 100.0))
    } else {
        (false, "zero_input_power".to_string(), 0.0)
    };

    Metrics {
        mode,
        vout_avg: trap_avg(&ts, &vs),
        vout_ripple_pp: vmax - vmin,
        il_peak: ipk,
        il_valley: ivl,
        il_rms: trap_rms(&ts, &ils),
        vout_min: vmin,
        vout_max: vmax,
        p_in_w,
        p_out_w,
        p_loss_w,
        efficiency_pct,
        efficiency_valid,
        window_status,
        loss_breakdown,
    }
}
