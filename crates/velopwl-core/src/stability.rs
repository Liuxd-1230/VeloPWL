//! M6: Quantitative switching-circuit stability & dynamic health analyzer
//! (Floquet multipliers, damping ratio, subharmonic/period-doubling detection,
//! per-cycle multi-toggle / chattering detection, and AC multi-crossing / RHPZ summary).

use crate::ac::AcResult;
use crate::netlist::Netlist;
use crate::pop::PopResult;
use serde::Serialize;

#[derive(Clone, Debug, Serialize)]
pub struct FloquetMode {
    pub re: f64,
    pub im: f64,
    pub mag: f64,
    pub angle_deg: f64,
    pub natural_freq_hz: Option<f64>,
    pub damping_ratio: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct CycleEventSummary {
    pub total_events: usize,
    pub clock_edges: usize,
    pub diode_events: usize,
    pub diode_toggles: u64,
    pub comparator_events: usize,
    pub multi_toggle_detected: bool,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug, Serialize)]
pub struct AcStabilitySummary {
    pub mode: String,
    pub dc_gain_db: f64,
    pub max_mag_db: f64,
    pub peaking_db: f64,
    pub crossings_count: usize,
    pub worst_fc_hz: Option<f64>,
    pub worst_phase_margin_deg: Option<f64>,
    pub gain_margin_db: Option<f64>,
    pub min_phase_deg: f64,
    pub rhpz_suspected: bool,
    pub secondary_crossing_risk: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct StabilityReport {
    pub pop_converged: bool,
    pub pop_residual: f64,
    pub switching_freq_hz: Option<f64>,
    pub max_floquet_mag: f64,
    pub floquet_stable: bool,
    pub floquet_modes: Vec<FloquetMode>,
    pub dominant_damping_ratio: Option<f64>,
    pub dominant_osc_freq_hz: Option<f64>,
    pub damping_classification: String,
    pub subharmonic_risk: bool,
    pub subharmonic_reason: Option<String>,
    pub cycle_events: CycleEventSummary,
    pub ac_summary: Option<AcStabilitySummary>,
    pub overall_health: String,
    pub recommendations: Vec<String>,
}

/// Real Francis/QR iteration (with Wilkinson shifts) to extract all real and complex
/// eigenvalues of a small dense real matrix A (typical n = 1..12).
fn eigenvalues_real_matrix(mat: &[Vec<f64>]) -> Vec<(f64, f64)> {
    let n = mat.len();
    if n == 0 {
        return vec![];
    }
    if n == 1 {
        return vec![(mat[0][0], 0.0)];
    }
    if n == 2 {
        return eig2x2(mat[0][0], mat[0][1], mat[1][0], mat[1][1]);
    }

    // Copy to mutable square matrix and reduce to upper Hessenberg via Householder reflections
    let mut h: Vec<Vec<f64>> = mat.to_vec();
    for k in 0..(n.saturating_sub(2)) {
        let mut norm2 = 0.0;
        for i in (k + 1)..n {
            norm2 += h[i][k] * h[i][k];
        }
        let norm = norm2.sqrt();
        if norm <= 1e-18 {
            continue;
        }
        let alpha = if h[k + 1][k] >= 0.0 { -norm } else { norm };
        let mut v = vec![0.0; n];
        v[k + 1] = h[k + 1][k] - alpha;
        for i in (k + 2)..n {
            v[i] = h[i][k];
        }
        let vnorm2: f64 = v.iter().map(|x| x * x).sum();
        if vnorm2 <= 1e-30 {
            continue;
        }
        let beta = 2.0 / vnorm2;
        // H = (I - beta v v^T) H
        for j in k..n {
            let mut dot = 0.0;
            for i in (k + 1)..n {
                dot += v[i] * h[i][j];
            }
            for i in (k + 1)..n {
                h[i][j] -= beta * dot * v[i];
            }
        }
        // H = H (I - beta v v^T)
        for i in 0..n {
            let mut dot = 0.0;
            for j in (k + 1)..n {
                dot += h[i][j] * v[j];
            }
            for j in (k + 1)..n {
                h[i][j] -= beta * dot * v[j];
            }
        }
    }

    // Shifted QR iteration with deflation
    let mut eigs: Vec<(f64, f64)> = Vec::with_capacity(n);
    let mut m = n;
    let mut iter = 0usize;
    let max_iter = 400 * n;

    while m > 0 && iter < max_iter {
        if m == 1 {
            eigs.push((h[0][0], 0.0));
            break;
        }
        if m == 2 {
            eigs.extend(eig2x2(h[0][0], h[0][1], h[1][0], h[1][1]));
            break;
        }
        // Check for deflation at bottom subdiagonal
        let tol = 1e-12 * (h[m - 2][m - 2].abs() + h[m - 1][m - 1].abs()).max(1e-12);
        if h[m - 1][m - 2].abs() <= tol {
            eigs.push((h[m - 1][m - 1], 0.0));
            m -= 1;
            continue;
        }
        let tol2 = 1e-12 * (h[m - 3][m - 3].abs() + h[m - 2][m - 2].abs()).max(1e-12);
        if h[m - 2][m - 3].abs() <= tol2 {
            eigs.extend(eig2x2(
                h[m - 2][m - 2],
                h[m - 2][m - 1],
                h[m - 1][m - 2],
                h[m - 1][m - 1],
            ));
            m -= 2;
            continue;
        }

        // Single-shift QR step using Wilkinson shift (or small ad-hoc shift every 25 iters)
        let shift = if iter % 25 == 24 {
            h[m - 1][m - 2].abs() + h[m - 2][m - 3].abs()
        } else {
            let a = h[m - 2][m - 2];
            let b = h[m - 2][m - 1];
            let c = h[m - 1][m - 2];
            let d = h[m - 1][m - 1];
            let tr = a + d;
            let det = a * d - b * c;
            let disc = tr * tr - 4.0 * det;
            if disc >= 0.0 {
                let s = disc.sqrt();
                let r1 = 0.5 * (tr + s);
                let r2 = 0.5 * (tr - s);
                if (r1 - d).abs() < (r2 - d).abs() {
                    r1
                } else {
                    r2
                }
            } else {
                d
            }
        };

        // Shift H <- H - shift*I
        for i in 0..m {
            h[i][i] -= shift;
        }
        // Givens QR factorization of upper Hessenberg H[0..m, 0..m]
        let mut cs = vec![1.0; m - 1];
        let mut sn = vec![0.0; m - 1];
        for i in 0..(m - 1) {
            let x = h[i][i];
            let y = h[i + 1][i];
            let r = x.hypot(y);
            if r > 1e-30 {
                let c = x / r;
                let s = y / r;
                cs[i] = c;
                sn[i] = s;
                for j in i..m {
                    let t1 = c * h[i][j] + s * h[i + 1][j];
                    let t2 = -s * h[i][j] + c * h[i + 1][j];
                    h[i][j] = t1;
                    h[i + 1][j] = t2;
                }
            }
        }
        // Multiply R * Q + shift * I
        for i in 0..(m - 1) {
            let c = cs[i];
            let s = sn[i];
            let rmax = (i + 2).min(m);
            for row in 0..rmax {
                let t1 = c * h[row][i] + s * h[row][i + 1];
                let t2 = -s * h[row][i] + c * h[row][i + 1];
                h[row][i] = t1;
                h[row][i + 1] = t2;
            }
        }
        for i in 0..m {
            h[i][i] += shift;
        }
        iter += 1;
    }

    // Fallback if any block didn't fully deflate
    let mut k = 0;
    while eigs.len() < n && k < m {
        if k + 1 < m && h[k + 1][k].abs() > 1e-9 {
            eigs.extend(eig2x2(h[k][k], h[k][k + 1], h[k + 1][k], h[k + 1][k + 1]));
            k += 2;
        } else {
            eigs.push((h[k][k], 0.0));
            k += 1;
        }
    }
    eigs
}

fn eig2x2(a: f64, b: f64, c: f64, d: f64) -> Vec<(f64, f64)> {
    let tr = a + d;
    let det = a * d - b * c;
    let disc = tr * tr - 4.0 * det;
    if disc >= 0.0 {
        let s = disc.sqrt();
        vec![(0.5 * (tr + s), 0.0), (0.5 * (tr - s), 0.0)]
    } else {
        let s = (-disc).sqrt();
        vec![(0.5 * tr, 0.5 * s), (0.5 * tr, -0.5 * s)]
    }
}

pub fn analyze_ac_stability(mode: &str, ac: &AcResult) -> AcStabilitySummary {
    let nyq_limit = ac.nyquist_hz.map_or(f64::INFINITY, |n| n * 1.0001);
    let mut crossings = 0usize;
    for i in 0..ac.points.len().saturating_sub(1) {
        let (p0, p1) = (&ac.points[i], &ac.points[i + 1]);
        if p0.freq_hz > nyq_limit {
            break;
        }
        if p0.mag_db >= 0.0 && p1.mag_db < 0.0 {
            crossings += 1;
        }
    }
    let min_phase_deg = ac
        .points
        .iter()
        .filter(|p| p.freq_hz <= nyq_limit)
        .map(|p| p.phase_deg)
        .fold(f64::INFINITY, f64::min);
    let min_phase_deg = if min_phase_deg.is_finite() {
        min_phase_deg
    } else {
        0.0
    };
    let dc_phase_deg = ac.points.first().map(|p| p.phase_deg).unwrap_or(0.0);
    let phase_drop_from_dc = dc_phase_deg - min_phase_deg;
    let peaking_db = (ac.max_mag_db - ac.dc_gain_db).max(0.0);
    let rhpz_suspected = mode == "gvd" && phase_drop_from_dc > 200.0;
    let secondary_crossing_risk = crossings >= 2;
    AcStabilitySummary {
        mode: mode.to_string(),
        dc_gain_db: ac.dc_gain_db,
        max_mag_db: ac.max_mag_db,
        peaking_db,
        crossings_count: crossings,
        worst_fc_hz: ac.fc_hz,
        worst_phase_margin_deg: ac.phase_margin_deg,
        gain_margin_db: ac.gain_margin_db,
        min_phase_deg,
        rhpz_suspected,
        secondary_crossing_risk,
    }
}

pub fn analyze_stability(
    net: &Netlist,
    pop: &PopResult,
    ac: Option<(&str, &AcResult)>,
) -> StabilityReport {
    let period = pop.period.or_else(|| net.switching_period());
    let fsw = period.map(|t| 1.0 / t);

    let raw_eigs = eigenvalues_real_matrix(&pop.monodromy_phi);
    let mut modes: Vec<FloquetMode> = Vec::with_capacity(raw_eigs.len());
    let mut max_mag = 0.0_f64;
    let mut nonfinite_eigenvalue = pop.monodromy_phi.iter().flatten().any(|v| !v.is_finite());

    for (re, im) in raw_eigs {
        let mag = re.hypot(im);
        if mag.is_finite() {
            max_mag = max_mag.max(mag);
        } else {
            nonfinite_eigenvalue = true;
            max_mag = f64::INFINITY;
        }
        let angle_rad = im.atan2(re);
        let angle_deg = angle_rad.to_degrees();
        let (nat_freq, zeta) = if let Some(t) = period {
            if mag > 1e-12 && mag.is_finite() {
                let sigma = mag.ln() / t;
                let omega_d = angle_rad.abs() / t;
                let omega_n = sigma.hypot(omega_d);
                if omega_n > 1e-6 {
                    let z = -sigma / omega_n;
                    let fn_hz = omega_n / (2.0 * std::f64::consts::PI);
                    (Some(fn_hz), Some(z))
                } else {
                    (None, None)
                }
            } else {
                (None, None)
            }
        } else {
            (None, None)
        };
        modes.push(FloquetMode {
            re,
            im,
            mag,
            angle_deg,
            natural_freq_hz: nat_freq,
            damping_ratio: zeta,
        });
    }
    modes.sort_by(|a, b| b.mag.partial_cmp(&a.mag).unwrap_or(std::cmp::Ordering::Equal));
    if nonfinite_eigenvalue {
        max_mag = f64::INFINITY;
    }

    // Identify dominant oscillatory complex pair (or slowest mode) for damping classification
    let osc_mode = modes
        .iter()
        .find(|m| m.im.abs() > 1e-6 && m.natural_freq_hz.map_or(false, |f| f > 1.0));
    let dominant_damping_ratio = osc_mode
        .and_then(|m| m.damping_ratio)
        .or_else(|| modes.first().and_then(|m| m.damping_ratio));
    let dominant_osc_freq_hz = osc_mode.and_then(|m| m.natural_freq_hz);

    let damping_classification = match dominant_damping_ratio {
        Some(z) if z < 0.0 => "负阻尼 (不稳定振荡)".to_string(),
        Some(z) if z < 0.15 => "严重欠阻尼 (强振铃风险)".to_string(),
        Some(z) if z < 0.4 => "轻度欠阻尼 (存在过冲振铃)".to_string(),
        Some(z) if z < 0.85 => "良好阻尼 (稳定响应)".to_string(),
        Some(_) => "过阻尼 (无振铃)".to_string(),
        None => "未知".to_string(),
    };

    // Subharmonic / period-doubling & Neimark-Sacker instability detection:
    // Note: a slow positive real integrator pole (e.g. f_p = 100Hz at f_sw = 200kHz) naturally has
    // lambda = exp(-2*pi*100/200k) = +0.9969 (completely stable, angle = 0 deg).
    // True subharmonic risk occurs on the NEGATIVE real axis (lambda -> -1), or when any eigenvalue
    // leaves the unit circle (|lambda| >= 1.0), or an oscillatory complex pair hugs the unit circle.
    let mut subharmonic_risk = false;
    let mut subharmonic_reason: Option<String> = None;
    for m in &modes {
        if m.re < -0.5 && m.im.abs() < 0.25 * m.mag.max(1.0) && m.mag > 0.7 {
            subharmonic_risk = true;
            subharmonic_reason = Some(format!(
                "检测到负实轴主导 Floquet 乘子 λ={:.3} (|λ|={:.3})，存在倍周期/次谐波振荡风险",
                m.re, m.mag
            ));
            break;
        }
    }
    if !subharmonic_risk && max_mag >= 1.0 {
        subharmonic_risk = true;
        subharmonic_reason = Some(format!(
            "最大 Floquet 乘子 |λ|={:.4} ≥ 1.0，周期稳态已越出单位圆失稳",
            max_mag
        ));
    }
    if nonfinite_eigenvalue {
        subharmonic_risk = true;
        subharmonic_reason =
            Some("Floquet 特征值含 NaN/Inf，不能判定为稳定（通常来自未收敛或非有限 POP 状态）".into());
    }
    if !subharmonic_risk {
        if let Some(m) = modes.iter().find(|m| m.im.abs() > 1e-4 && m.mag >= 0.999) {
            subharmonic_risk = true;
            subharmonic_reason = Some(format!(
                "复共轭振荡模态 |λ|={:.4} (∠{:.1}°) 贴近单位圆，存在自激/次谐波振荡风险",
                m.mag, m.angle_deg
            ));
        }
    }

    // Per-cycle event & multi-toggle analysis
    let mut clock_edges = 0usize;
    let mut diode_events = 0usize;
    let mut comp_events = 0usize;
    for ev in &pop.one_cycle_events {
        match ev.kind.as_str() {
            "clock" => clock_edges += 1,
            "diode" => diode_events += 1,
            "comp" => comp_events += 1,
            _ => {}
        }
    }
    let diode_cnt = net.diode_indices().len().max(1) as u64;
    let comp_cnt = net.comparator_indices().len();
    let mut ev_notes = Vec::new();
    let mut multi_toggle_detected = false;
    if comp_cnt > 0 && comp_events > comp_cnt * 2 {
        multi_toggle_detected = true;
        ev_notes.push(format!(
            "单周期比较器发生 {} 次翻转（正常应 ≤ {} 次），存在一周期多跳/噪声抖动",
            comp_events,
            comp_cnt * 2
        ));
    }
    if pop.one_cycle_diode_toggles > diode_cnt * 2 + 1 {
        multi_toggle_detected = true;
        ev_notes.push(format!(
            "单周期二极管切换 {} 次（正常每只二极管 ≤ 2 次），存在高频谐振/多跳风险",
            pop.one_cycle_diode_toggles
        ));
    }
    if ev_notes.is_empty() {
        ev_notes.push(format!(
            "单周期切换干净：时钟沿 {} 次，比较器 {} 次，二极管切换 {} 次",
            clock_edges, comp_events, pop.one_cycle_diode_toggles
        ));
    }

    let ac_summary = ac.map(|(m, a)| analyze_ac_stability(m, a));
    let is_closed_loop_ac = ac_summary.as_ref().map_or(false, |a| a.mode == "loop_gain");

    let mut recommendations = Vec::new();
    if let Some(ref a) = ac_summary {
        if is_closed_loop_ac && a.secondary_crossing_risk {
            recommendations.push(format!(
                "AC 出现 {} 次 0 dB 下穿（谐振峰二次穿越风险），建议增加输出电容 ESR 阻尼或降低比例增益 Kp",
                a.crossings_count
            ));
        }
        if is_closed_loop_ac {
            if let Some(pm) = a.worst_phase_margin_deg {
                if pm < 45.0 {
                    recommendations.push(format!(
                        "最差相位裕度仅 {:.1}° (< 45°)，建议增加相位超前/ESR 零点或降低穿越频率",
                        pm
                    ));
                }
            }
        }
        if a.rhpz_suspected {
            recommendations.push(
                "检测到右半平面零点 (RHPZ) 非最小相位跌落，闭环带宽应控制在 f_RHPZ 的 1/5 以下".to_string(),
            );
        }
    }
    if subharmonic_risk {
        recommendations.push("存在次谐波/失稳风险，请检查占空比、环路增益或加入斜坡/ESR 阻尼".to_string());
    }
    if multi_toggle_detected {
        recommendations.push("检测到单周期多跳，建议给比较器加迟滞 (hyst) 或滤波纹波".to_string());
    }
    if nonfinite_eigenvalue {
        recommendations
            .push("单值矩阵含非有限元素或特征值非有限，请先修复 POP/数值发散后再评估稳定性".to_string());
    }
    if let Some(z) = dominant_damping_ratio {
        if z < 0.12 {
            recommendations.push(format!(
                "主导模态阻尼比 ζ={:.2} 偏低（Q≈{:.1}），建议适当提高电容 ESR 或优化 LC 参数",
                z,
                1.0 / (2.0 * z.max(1e-3))
            ));
        }
    }

    let floquet_stable = pop.converged && max_mag.is_finite() && max_mag < 1.0 && !nonfinite_eigenvalue;
    let overall_health = if !floquet_stable || subharmonic_risk {
        "UNSTABLE_OR_RISK"
    } else if multi_toggle_detected
        || (is_closed_loop_ac
            && ac_summary
                .as_ref()
                .and_then(|a| a.worst_phase_margin_deg)
                .map_or(false, |pm| pm < 45.0))
        || (is_closed_loop_ac && ac_summary.as_ref().map_or(false, |a| a.secondary_crossing_risk))
        || dominant_damping_ratio.map_or(false, |z| z < 0.12)
    {
        "MARGINAL"
    } else {
        "HEALTHY"
    }
    .to_string();

    StabilityReport {
        pop_converged: pop.converged,
        pop_residual: pop.residual_norm,
        switching_freq_hz: fsw,
        max_floquet_mag: max_mag,
        floquet_stable,
        floquet_modes: modes,
        dominant_damping_ratio,
        dominant_osc_freq_hz,
        damping_classification,
        subharmonic_risk,
        subharmonic_reason,
        cycle_events: CycleEventSummary {
            total_events: pop.one_cycle_events.len(),
            clock_edges,
            diode_events,
            diode_toggles: pop.one_cycle_diode_toggles,
            comparator_events: comp_events,
            multi_toggle_detected,
            notes: ev_notes,
        },
        ac_summary,
        overall_health,
        recommendations,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metrics::Metrics;
    use crate::netlist::Netlist;
    use crate::pop::PopResult;
    use crate::transient::initial_state;
    use velopwl_ir::CircuitIR;

    #[test]
    fn nonfinite_monodromy_is_not_floquet_stable() {
        let ir: CircuitIR =
            serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
        let net = Netlist::from_ir(&ir).unwrap();
        let pop = PopResult {
            converged: true,
            iterations: 1,
            residual_norm: 0.0,
            period: Some(5e-6),
            triggered: false,
            trigger: None,
            steady_state_vec: vec![5.0, 0.8],
            steady_state: initial_state(&net),
            monodromy_phi: vec![vec![f64::NAN, 0.0], vec![0.0, f64::INFINITY]],
            one_cycle_samples: vec![],
            one_cycle_probe_names: vec![],
            one_cycle_probe_series: vec![],
            one_cycle_events: vec![],
            one_cycle_diode_toggles: 0,
            metrics: Metrics::default(),
            diagnostics: vec![],
            warmup_cycles: 0,
            elapsed_ms: 0.0,
        };
        let stab = analyze_stability(&net, &pop, None);
        assert!(!stab.floquet_stable);
        assert_eq!(stab.overall_health, "UNSTABLE_OR_RISK");
        assert!(stab.subharmonic_risk);
    }
}
