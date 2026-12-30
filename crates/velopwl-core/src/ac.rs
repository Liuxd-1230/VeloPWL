//! M2-b: switching-circuit direct AC sweep by Floquet / sampled-data linearization.

use crate::netlist::{
    CompiledProbe, Device, IntegrationMethod, Netlist, ProbeTarget, SignalRef, SwitchControlSpec,
    WaveformSpec,
};
use crate::pop::{state_dim, state_from_vec, state_from_vec_like, vec_from_state, PopResult};
use crate::transient::{run_transient_from, run_transient_until_trigger, solve_linear};
use velopwl_ir::{Diagnostic, Severity};

#[derive(Clone, Debug)]
pub struct AcOptions {
    pub f_start: f64,
    pub f_stop: f64,
    pub points_per_decade: u32,
    pub duty_delta: f64,
}

impl Default for AcOptions {
    fn default() -> Self {
        Self {
            f_start: 10.0,
            f_stop: 50_000.0,
            points_per_decade: 60,
            duty_delta: 1e-5,
        }
    }
}

#[derive(Clone, Debug)]
pub struct AcPoint {
    pub freq_hz: f64,
    pub mag_db: f64,
    pub phase_deg: f64,
    pub re: f64,
    pub im: f64,
}

#[derive(Clone, Debug)]
pub struct AcResult {
    pub converged: bool,
    pub points: Vec<AcPoint>,
    pub dc_gain_db: f64,
    pub fc_hz: Option<f64>,
    pub phase_margin_deg: Option<f64>,
    pub gain_margin_db: Option<f64>,
    pub resonant_peak_hz: Option<f64>,
    pub max_mag_db: f64,
    pub fsw_hz: Option<f64>,
    pub nyquist_hz: Option<f64>,
    pub aliased_beyond_nyquist: bool,
    pub diagnostics: Vec<Diagnostic>,
}

fn ac_fail(code: &str, msg: impl Into<String>) -> AcResult {
    AcResult {
        converged: false,
        points: vec![],
        dc_gain_db: 0.0,
        fc_hz: None,
        phase_margin_deg: None,
        gain_margin_db: None,
        resonant_peak_hz: None,
        max_mag_db: 0.0,
        fsw_hz: None,
        nyquist_hz: None,
        aliased_beyond_nyquist: false,
        diagnostics: vec![Diagnostic::error(code, msg.into())],
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct C64 {
    re: f64,
    im: f64,
}
impl C64 {
    fn new(re: f64, im: f64) -> Self {
        Self { re, im }
    }
    fn add(self, o: Self) -> Self {
        Self::new(self.re + o.re, self.im + o.im)
    }
    fn sub(self, o: Self) -> Self {
        Self::new(self.re - o.re, self.im - o.im)
    }
    fn mul(self, o: Self) -> Self {
        Self::new(self.re * o.re - self.im * o.im, self.re * o.im + self.im * o.re)
    }
    fn div(self, o: Self) -> Self {
        let d = o.re * o.re + o.im * o.im;
        Self::new(
            (self.re * o.re + self.im * o.im) / d,
            (self.im * o.re - self.re * o.im) / d,
        )
    }
    fn abs(self) -> f64 {
        (self.re * self.re + self.im * self.im).sqrt()
    }
}

fn csolve(mut a: Vec<Vec<C64>>, mut b: Vec<C64>) -> Option<Vec<C64>> {
    let n = b.len();
    for k in 0..n {
        let mut piv = k;
        let mut best = a[k][k].abs();
        for i in (k + 1)..n {
            if a[i][k].abs() > best {
                best = a[i][k].abs();
                piv = i;
            }
        }
        if !(best > 1e-300) {
            return None;
        }
        if piv != k {
            a.swap(k, piv);
            b.swap(k, piv);
        }
        let p = a[k][k];
        for i in (k + 1)..n {
            let f = a[i][k].div(p);
            if f.abs() == 0.0 {
                continue;
            }
            a[i][k] = C64::default();
            for j in (k + 1)..n {
                a[i][j] = a[i][j].sub(f.mul(a[k][j]));
            }
            b[i] = b[i].sub(f.mul(b[k]));
        }
    }
    let mut x = vec![C64::default(); n];
    for i in (0..n).rev() {
        let mut s = b[i];
        for j in (i + 1)..n {
            s = s.sub(a[i][j].mul(x[j]));
        }
        x[i] = s.div(a[i][i]);
        if !x[i].re.is_finite() || !x[i].im.is_finite() {
            return None;
        }
    }
    Some(x)
}

const DUTY_EPS: f64 = 1e-4;
const DUTY_MIN: f64 = 1e-4;
const DUTY_MAX: f64 = 1.0 - 1e-4;

fn clamp_duty(d: f64) -> f64 {
    d.clamp(DUTY_MIN, DUTY_MAX)
}

fn duty_close(a: f64, b: f64) -> bool {
    (a - b).abs() <= DUTY_EPS
}

fn clock_duties(net: &Netlist) -> Vec<f64> {
    net.devices
        .iter()
        .filter_map(|d| {
            if let Device::PwlSwitch {
                control: SwitchControlSpec::Clock(clock),
                ..
            } = d
            {
                Some(clock.duty)
            } else {
                None
            }
        })
        .collect()
}

fn pulse_duties(net: &Netlist) -> Vec<f64> {
    net.devices
        .iter()
        .filter_map(|d| {
            if let Device::Vsource {
                waveform: crate::netlist::WaveformSpec::Pulse { width, period, .. },
                ..
            } = d
            {
                if *period > 0.0 {
                    Some(*width / *period)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect()
}

/// Control duty is the first clock/pulse duty (high-side / PWM command). Complementary
/// switches keep duty ≈ 1-D; multiphase legs that already share D stay locked together.
fn duty_of(net: &Netlist) -> Option<f64> {
    clock_duties(net)
        .into_iter()
        .next()
        .or_else(|| pulse_duties(net).into_iter().next())
}

fn perturb_clock_duty(orig: f64, d0: f64, d_new: f64) -> f64 {
    if duty_close(orig, d0) {
        clamp_duty(d_new)
    } else if duty_close(orig, 1.0 - d0) {
        clamp_duty(1.0 - d_new)
    } else {
        orig
    }
}

fn net_with_duty(net: &Netlist, duty: f64) -> Netlist {
    let mut n = net.clone();
    let clocks = clock_duties(net);
    if let Some(&d0) = clocks.first() {
        for d in &mut n.devices {
            if let Device::PwlSwitch {
                control: SwitchControlSpec::Clock(clock),
                ..
            } = d
            {
                let orig = clock.duty;
                clock.duty = perturb_clock_duty(orig, d0, duty);
                // Complementary legs turn on at the control switch turn-off. Sliding D
                // without sliding that phase would overlap both devices (shoot-through).
                if duty_close(orig, 1.0 - d0) {
                    clock.phase = (clock.phase + (duty - d0) * clock.period).rem_euclid(clock.period);
                }
            }
        }
        return n;
    }
    if let Some(d0) = pulse_duties(net).into_iter().next() {
        for d in &mut n.devices {
            if let Device::Vsource {
                waveform:
                    crate::netlist::WaveformSpec::Pulse {
                        width, period, delay, ..
                    },
                ..
            } = d
            {
                if *period > 0.0 {
                    let orig = *width / *period;
                    *width = perturb_clock_duty(orig, d0, duty) * *period;
                    if duty_close(orig, 1.0 - d0) {
                        *delay += (duty - d0) * *period;
                    }
                }
            }
        }
    }
    n
}

fn node_has_vsource_not_ground(net: &Netlist, node: usize) -> bool {
    net.devices.iter().any(|d| match d {
        Device::Vsource { a, b, .. } => (*a == node || *b == node) && node != net.ground,
        _ => false,
    })
}

/// Convert every PwlSwitch to a clock while preserving complementary half-bridge pairs.
/// High-side (shares a switching node with a ground-referenced low-side) keeps `d_star`;
/// the complementary device gets `1-d_star` at phase `d_star * T`.
fn freeze_switches_open_loop(ol: &mut Netlist, fsw: f64, d_star: f64) -> bool {
    let period = 1.0 / fsw;
    let d_star = clamp_duty(d_star);
    let switches: Vec<(usize, usize, usize, Option<crate::netlist::ClockSpec>)> = ol
        .devices
        .iter()
        .enumerate()
        .filter_map(|(i, d)| {
            if let Device::PwlSwitch { a, b, control, .. } = d {
                let clk = match control {
                    SwitchControlSpec::Clock(c) => Some(*c),
                    SwitchControlSpec::Signal { .. } => None,
                };
                Some((i, *a, *b, clk))
            } else {
                None
            }
        })
        .collect();
    if switches.is_empty() {
        return false;
    }

    let d0 = switches
        .iter()
        .find_map(|(_, _, _, clk)| clk.map(|c| c.duty))
        .unwrap_or(d_star);

    let mut assigned = vec![false; ol.devices.len()];
    for i in 0..switches.len() {
        let (idx_i, a_i, b_i, clk_i) = switches[i];
        if assigned[idx_i] {
            continue;
        }
        for j in (i + 1)..switches.len() {
            let (idx_j, a_j, b_j, clk_j) = switches[j];
            if assigned[idx_j] {
                continue;
            }
            let shared = [a_i, b_i]
                .iter()
                .any(|n| *n != ol.ground && (*n == a_j || *n == b_j));
            if !shared {
                continue;
            }
            let i_gnd = a_i == ol.ground || b_i == ol.ground;
            let j_gnd = a_j == ol.ground || b_j == ol.ground;
            let i_sup = node_has_vsource_not_ground(ol, a_i) || node_has_vsource_not_ground(ol, b_i);
            let j_sup = node_has_vsource_not_ground(ol, a_j) || node_has_vsource_not_ground(ol, b_j);
            let (hi_idx, lo_idx, hi_clk) = if i_sup && j_gnd {
                (idx_i, idx_j, clk_i)
            } else if j_sup && i_gnd {
                (idx_j, idx_i, clk_j)
            } else {
                continue;
            };
            let phase_hi = hi_clk.map(|c| c.phase).unwrap_or(0.0);
            if let Device::PwlSwitch { control, .. } = &mut ol.devices[hi_idx] {
                if let Ok(clk) = crate::netlist::ClockSpec::from_freq(fsw, d_star, 0.0) {
                    let mut clk = clk;
                    clk.phase = phase_hi;
                    *control = SwitchControlSpec::Clock(clk);
                }
            }
            if let Device::PwlSwitch { control, .. } = &mut ol.devices[lo_idx] {
                if let Ok(mut clk) = crate::netlist::ClockSpec::from_freq(fsw, clamp_duty(1.0 - d_star), 0.0)
                {
                    clk.phase = phase_hi + d_star * period;
                    *control = SwitchControlSpec::Clock(clk);
                }
            }
            assigned[hi_idx] = true;
            assigned[lo_idx] = true;
            break;
        }
    }

    for (idx, _, _, clk) in switches {
        if assigned[idx] {
            continue;
        }
        let duty = if let Some(c) = clk {
            perturb_clock_duty(c.duty, d0, d_star)
        } else {
            d_star
        };
        let phase_deg = clk.map(|c| c.phase / period * 360.0).unwrap_or(0.0);
        if let Device::PwlSwitch { control, .. } = &mut ol.devices[idx] {
            if let Ok(clk) = crate::netlist::ClockSpec::from_freq(fsw, duty, phase_deg) {
                *control = SwitchControlSpec::Clock(clk);
            }
        }
        assigned[idx] = true;
    }
    assigned.iter().any(|&a| a)
}

/// Gamma_d = dP(x*, D)/dD by central difference over one full switching period.
pub fn gamma_d(net: &Netlist, pop: &PopResult, delta: f64) -> Option<Vec<f64>> {
    let period = net.switching_period()?;
    let t0 = net.options.t_start;
    let d0 = duty_of(net)?;
    let x = &pop.steady_state_vec;
    let np = net_with_duty(net, d0 + delta);
    let nm = net_with_duty(net, d0 - delta);
    let sp = state_from_vec(&np, x, t0);
    let sm = state_from_vec(&nm, x, t0);
    let (rp, ep) = run_transient_from(&np, sp, t0 + period, false);
    let (rm, em) = run_transient_from(&nm, sm, t0 + period, false);
    if !rp.converged || !rm.converged {
        return None;
    }
    let vp = vec_from_state(&np, &ep);
    let vm = vec_from_state(&nm, &em);
    Some(vp.iter().zip(&vm).map(|(a, b)| (a - b) / (2.0 * delta)).collect())
}

enum OutputObservation {
    DirectStateSlot(usize),
    LinearRow(Vec<f64>),
}

/// Determine how target_node depends on the dynamic state vector x*.
/// - If a capacitor is connected directly between target_node and ground (no ESR/ESL), use the exact
///   state slot directly (preserving bit-for-bit M2/M3b/M4 parity).
/// - Otherwise (e.g. capacitor with ESR/ESL or series parasitic network), compute the exact linear
///   output row C_out = dv(out_node)/dx at steady state so ESR zero and ESL self-resonance appear accurately!
fn output_observation_for(
    net: &Netlist,
    pop: &PopResult,
    target_node: Option<&str>,
) -> Option<OutputObservation> {
    let out_node = target_node
        .and_then(|name| {
            net.node_names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
        })
        .unwrap_or_else(|| net.output_node_index());

    // Direct capacitor between out_node and ground?
    let mut k = 0usize;
    for d in &net.devices {
        match d {
            Device::Capacitor { a, b, .. } => {
                if (*a == out_node && *b == net.ground) || (*b == out_node && *a == net.ground) {
                    return Some(OutputObservation::DirectStateSlot(k));
                }
                k += 1;
            }
            Device::Inductor { .. } => k += 1,
            _ => {}
        }
    }

    // General linear observation row C_out = dv(out_node)/dx via tiny-step steady-state MNA perturbation
    let ns = state_dim(net);
    if ns == 0 || pop.steady_state_vec.len() != ns {
        return None;
    }
    let t0 = net.options.t_start;
    let h_obs = {
        let raw = net.options.h_min * 10.0;
        if raw.is_finite() {
            raw.clamp(1e-11, 1e-9)
        } else {
            1e-10
        }
    };
    // Establish steady-state active diode/switch mode at t0+
    let mut base_st = state_from_vec(net, &pop.steady_state_vec, t0);
    let mut dummy_stats = crate::transient::SolveStats::default();
    let d_idx = net.diode_indices();
    let pref = vec![false; d_idx.len()];
    if let Some(m) = crate::transient::solve_lcp_modes(net, &base_st, h_obs, &pref, &mut dummy_stats) {
        for (j, &di) in d_idx.iter().enumerate() {
            base_st.diode_on[di] = m[j];
        }
    }
    let mut row = vec![0.0; ns];
    for j in 0..ns {
        let eps = (1e-5 * pop.steady_state_vec[j].abs()).max(1e-5);
        let mut xp = pop.steady_state_vec.clone();
        xp[j] += eps;
        let mut xm = pop.steady_state_vec.clone();
        xm[j] -= eps;
        let mut sp = state_from_vec(net, &xp, t0);
        sp.diode_on = base_st.diode_on.clone();
        sp.switch_on = base_st.switch_on.clone();
        let mut sm = state_from_vec(net, &xm, t0);
        sm.diode_on = base_st.diode_on.clone();
        sm.switch_on = base_st.switch_on.clone();
        let vp = solve_linear(net, &sp, h_obs, IntegrationMethod::BackwardEuler)
            .map(|xv| net.node_voltage(&xv, out_node))?;
        let vm = solve_linear(net, &sm, h_obs, IntegrationMethod::BackwardEuler)
            .map(|xv| net.node_voltage(&xv, out_node))?;
        row[j] = (vp - vm) / (2.0 * eps);
    }
    Some(OutputObservation::LinearRow(row))
}

fn interp_log_f(f0: f64, f1: f64, y0: f64, y1: f64, y: f64) -> f64 {
    let t = (y - y0) / (y1 - y0);
    let lf = f0.ln() + t * (f1.ln() - f0.ln());
    lf.exp()
}

fn sweep_from_gamma(
    net: &Netlist,
    pop: &PopResult,
    gamma: Vec<f64>,
    opt: &AcOptions,
    target_node: Option<&str>,
) -> AcResult {
    let mut diagnostics = Vec::new();
    let ns = state_dim(net);
    let Some(obs) = output_observation_for(net, pop, target_node) else {
        return ac_fail("AC-NO-OUTPUT", "no output observation available");
    };
    let Some(period) = pop.period.or_else(|| net.switching_period()) else {
        return ac_fail("AC-NO-PERIOD", "no switching period available");
    };
    let npts = ((opt.f_stop / opt.f_start).log10() * opt.points_per_decade as f64).round() as usize + 1;
    let mut pts: Vec<AcPoint> = Vec::with_capacity(npts);
    for k in 0..npts {
        let f = opt.f_start * 10.0_f64.powf(k as f64 / opt.points_per_decade as f64);
        let w = 2.0 * std::f64::consts::PI * f;
        let th = w * period;
        let z = C64::new(th.cos(), th.sin());
        let mut a = vec![vec![C64::default(); ns]; ns];
        for i in 0..ns {
            for j in 0..ns {
                a[i][j] = C64::new(-pop.monodromy_phi[i][j], 0.0);
            }
            a[i][i] = a[i][i].add(z);
        }
        let b: Vec<C64> = gamma.iter().map(|g| C64::new(*g, 0.0)).collect();
        let Some(xh) = csolve(a, b) else {
            diagnostics.push(Diagnostic::error("AC-SINGULAR", format!("singular at f={f}")));
            continue;
        };
        let g = match &obs {
            OutputObservation::DirectStateSlot(out_idx) => xh[*out_idx],
            OutputObservation::LinearRow(row) => {
                let mut acc = C64::default();
                for j in 0..ns {
                    acc = acc.add(C64::new(row[j] * xh[j].re, row[j] * xh[j].im));
                }
                acc
            }
        };
        let mag = 20.0 * g.abs().max(1e-300).log10();
        pts.push(AcPoint {
            freq_hz: f,
            mag_db: mag,
            phase_deg: 0.0,
            re: g.re,
            im: g.im,
        });
    }
    finalize_points(pts, diagnostics, npts, Some(period))
}

pub fn sweep_control_to_output(net: &Netlist, pop: &PopResult, opt: &AcOptions) -> AcResult {
    sweep_control_to_node(net, pop, None, opt)
}

pub fn sweep_control_to_node(
    net: &Netlist,
    pop: &PopResult,
    output_node: Option<&str>,
    opt: &AcOptions,
) -> AcResult {
    if !pop.converged {
        return ac_fail("AC-NO-POP", "POP is not converged");
    }
    let Some(gamma) = gamma_d(net, pop, opt.duty_delta) else {
        return ac_fail("AC-GAMMA-FAIL", "failed to evaluate Gamma_d");
    };
    sweep_from_gamma(net, pop, gamma, opt, output_node)
}

/// Gamma_v = dP(x*, value of named Vsource)/dV by central difference.
pub fn gamma_vsource(net: &Netlist, pop: &PopResult, source_id: &str, delta: f64) -> Option<Vec<f64>> {
    let period = net.switching_period()?;
    let t0 = net.options.t_start;
    let x = &pop.steady_state_vec;
    let exists = net
        .devices
        .iter()
        .any(|d| matches!(d, Device::Vsource { id, .. } if id == source_id));
    if !exists {
        return None;
    }
    let mut np = net.clone();
    let mut nm = net.clone();
    for d in &mut np.devices {
        if let Device::Vsource { id, waveform, .. } = d {
            if id == source_id {
                waveform.offset_by(delta);
            }
        }
    }
    for d in &mut nm.devices {
        if let Device::Vsource { id, waveform, .. } = d {
            if id == source_id {
                waveform.offset_by(-delta);
            }
        }
    }
    let sp = state_from_vec(&np, x, t0);
    let sm = state_from_vec(&nm, x, t0);
    let (rp, ep) = run_transient_from(&np, sp, t0 + period, false);
    let (rm, em) = run_transient_from(&nm, sm, t0 + period, false);
    if !rp.converged || !rm.converged {
        return None;
    }
    let vp = vec_from_state(&np, &ep);
    let vm = vec_from_state(&nm, &em);
    Some(vp.iter().zip(&vm).map(|(a, b)| (a - b) / (2.0 * delta)).collect())
}

fn infer_feedback_factor(net: &Netlist, source_id: &str) -> f64 {
    let out_node = net.output_node_index();
    let ref_node = net.devices.iter().find_map(|d| match d {
        Device::Vsource { id, a, b, .. } if id == source_id => {
            if *a != net.ground {
                Some(*a)
            } else {
                Some(*b)
            }
        }
        _ => None,
    });
    let Some(rn) = ref_node else {
        return 1.0;
    };
    for c in &net.controls {
        if let crate::netlist::ControlBlock::Summer { ins, weights, .. } = c {
            let mut w_ref = None;
            let mut w_out = None;
            for (i, r) in ins.iter().enumerate() {
                if let crate::netlist::SignalRef::Node(n) = r {
                    if *n == rn {
                        w_ref = weights.get(i).copied();
                    }
                    if *n == out_node {
                        w_out = weights.get(i).copied();
                    }
                }
            }
            if let (Some(wr), Some(wo)) = (w_ref, w_out) {
                if wr.abs() > 1e-12 && wo.abs() > 1e-12 {
                    return (-wo / wr).abs();
                }
            }
        }
    }
    1.0
}

fn finalize_points(
    pts: Vec<AcPoint>,
    mut diagnostics: Vec<Diagnostic>,
    expected_len: usize,
    period: Option<f64>,
) -> AcResult {
    let mut pts = pts;
    if !pts.is_empty() {
        // Choose a high-SNR phase anchor near |G| <= 12 dB (avoids low-freq 1/(1-L) wrap glitches
        // when |T| > 50 dB at 10 Hz) and unwrap smoothly both forward and backward from the anchor.
        let anchor = pts
            .iter()
            .position(|p| p.mag_db <= 12.0)
            .unwrap_or(0);
        let mut a0 = pts[anchor].im.atan2(pts[anchor].re).to_degrees();
        if a0 > 90.0 {
            a0 -= 360.0;
        }
        pts[anchor].phase_deg = a0;
        // Unwrap forward: anchor -> end
        let mut prev = a0;
        for i in (anchor + 1)..pts.len() {
            let mut a = pts[i].im.atan2(pts[i].re).to_degrees();
            while a - prev > 180.0 {
                a -= 360.0;
            }
            while a - prev < -180.0 {
                a += 360.0;
            }
            prev = a;
            pts[i].phase_deg = a;
        }
        // Unwrap backward: anchor -> 0
        prev = a0;
        for i in (0..anchor).rev() {
            let mut a = pts[i].im.atan2(pts[i].re).to_degrees();
            while a - prev > 180.0 {
                a -= 360.0;
            }
            while a - prev < -180.0 {
                a += 360.0;
            }
            prev = a;
            pts[i].phase_deg = a;
        }
        // Align the global 360-degree integer multiple with the physical DC point pts[0] (#19):
        // - Non-inverting plants start near 0 deg; integrators near -90 deg; inductive Zout in (0, +90].
        // - Inverting plants (e.g. Inverting Buck-Boost 12V -> -12V, re < 0 at DC) MUST start at
        //   -180 deg rather than +180 deg so LC + RHPZ phase drop lands around -360..-450 deg instead
        //   of wrapping up by +360 deg into a bogus positive phase margin.
        let raw0 = pts[0].im.atan2(pts[0].re).to_degrees();
        let target0 = if raw0 > 95.0 { raw0 - 360.0 } else { raw0 };
        let shift = ((target0 - pts[0].phase_deg) / 360.0).round() * 360.0;
        if shift.abs() > 1.0 {
            for p in &mut pts {
                p.phase_deg += shift;
            }
        }
    }

    let fsw_hz = period.filter(|&t| t > 0.0 && t.is_finite()).map(|t| 1.0 / t);
    let nyquist_hz = fsw_hz.map(|f| 0.5 * f);
    let nyq_limit = nyquist_hz.map_or(f64::INFINITY, |nyq| nyq * 1.0001);
    let aliased_beyond_nyquist = nyquist_hz.map_or(false, |nyq| {
        pts.last().map_or(false, |p| p.freq_hz > nyq * 1.0001)
    });
    if aliased_beyond_nyquist {
        if let (Some(nyq), Some(last)) = (nyquist_hz, pts.last()) {
            diagnostics.push(Diagnostic::warning(
                "AC-NYQUIST-ALIAS",
                format!(
                    "扫描终止频率 {:.2} kHz 超过半开关频率 Nyquist 极限 f_sw/2 = {:.2} kHz；超过 f_sw/2 的频段属于离散采样混叠镜像，fc/PM/GM 仅在 f <= f_sw/2 有效频带内提取。",
                    last.freq_hz / 1e3,
                    nyq / 1e3
                ),
            ));
        }
    }

    let dc_gain_db = pts.first().map(|p| p.mag_db).unwrap_or(0.0);
    let max_mag_db = pts
        .iter()
        .filter(|p| p.freq_hz <= nyq_limit)
        .map(|p| p.mag_db)
        .fold(f64::NEG_INFINITY, f64::max);
    let max_mag_db = if max_mag_db.is_finite() {
        max_mag_db
    } else {
        pts.iter().map(|p| p.mag_db).fold(f64::NEG_INFINITY, f64::max)
    };
    let resonant_peak_hz = pts
        .iter()
        .filter(|p| p.freq_hz <= nyq_limit)
        .max_by(|a, b| a.mag_db.partial_cmp(&b.mag_db).unwrap_or(std::cmp::Ordering::Equal))
        .or_else(|| {
            pts.iter()
                .max_by(|a, b| a.mag_db.partial_cmp(&b.mag_db).unwrap_or(std::cmp::Ordering::Equal))
        })
        .map(|p| p.freq_hz);

    let mut fc = None;
    let mut pm: Option<f64> = None;
    let mut crossings = 0usize;
    for i in 0..pts.len().saturating_sub(1) {
        let (p0, p1) = (&pts[i], &pts[i + 1]);
        if p0.freq_hz > nyq_limit {
            break;
        }
        if p0.mag_db >= 0.0 && p1.mag_db < 0.0 {
            let f = interp_log_f(p0.freq_hz, p1.freq_hz, p0.mag_db, p1.mag_db, 0.0);
            if f > nyq_limit {
                continue;
            }
            crossings += 1;
            let t = -p0.mag_db / (p1.mag_db - p0.mag_db);
            let ph = p0.phase_deg + t * (p1.phase_deg - p0.phase_deg);
            let cand_pm = 180.0 + ph;
            if pm.map_or(true, |cur| cand_pm < cur) {
                fc = Some(f);
                pm = Some(cand_pm);
            }
        }
    }
    if crossings >= 2 {
        diagnostics.push(Diagnostic::warning(
            "AC-MULTI-CROSSING",
            format!("有效频带 (f <= f_sw/2) 内检测到 {crossings} 次 0 dB 下穿，已取最坏相位裕度穿越点。"),
        ));
    }

    let mut gm: Option<f64> = None;
    for i in 0..pts.len().saturating_sub(1) {
        let (p0, p1) = (&pts[i], &pts[i + 1]);
        if p0.freq_hz > nyq_limit {
            break;
        }
        if p0.phase_deg >= -180.0 && p1.phase_deg < -180.0 {
            let t = (-180.0 - p0.phase_deg) / (p1.phase_deg - p0.phase_deg);
            let f = interp_log_f(p0.freq_hz, p1.freq_hz, p0.phase_deg, p1.phase_deg, -180.0);
            if f > nyq_limit {
                continue;
            }
            let m = p0.mag_db + t * (p1.mag_db - p0.mag_db);
            let cand_gm = -m;
            if gm.map_or(true, |cur| cand_gm < cur) {
                gm = Some(cand_gm);
            }
        }
    }
    let has_errors = diagnostics.iter().any(|d| d.severity == Severity::Error);
    let converged = !has_errors && pts.len() == expected_len;
    AcResult {
        converged,
        points: pts,
        dc_gain_db,
        fc_hz: fc,
        phase_margin_deg: pm,
        gain_margin_db: gm,
        resonant_peak_hz,
        max_mag_db,
        fsw_hz,
        nyquist_hz,
        aliased_beyond_nyquist,
        diagnostics,
    }
}

/// Evaluate exact continuous-time compensator Hc(j*2*pi*f) from a compiled ControlBlock::Compensator.
fn eval_comp_block_c64(
    order: u8,
    omega_i: f64,
    omega_z1: f64,
    omega_p1: f64,
    omega_z2: f64,
    omega_p2: f64,
    freq_hz: f64,
) -> C64 {
    let w = (2.0 * std::f64::consts::PI * freq_hz).max(1e-6);
    let mut h = C64::new(0.0, -omega_i / w);
    if order >= 2 {
        let num = C64::new(1.0, w / omega_z1.max(1e-6));
        let den = C64::new(1.0, w / omega_p1.max(1e-6));
        h = h.mul(num.div(den));
    }
    if order >= 3 {
        let num = C64::new(1.0, w / omega_z2.max(1e-6));
        let den = C64::new(1.0, w / omega_p2.max(1e-6));
        h = h.mul(num.div(den));
    }
    h
}

/// For circuits using a unified `ControlBlock::Compensator`, compute exact loop gain
/// T(jw) = Fm * Hc(jw) * Gvd(jw) by breaking the loop at the converged closed-loop
/// duty cycle D* and calibrating the exact PWM ripple-slope modulator gain Fm from
/// the well-conditioned mid-high-frequency closed-loop sensitivity (avoiding high-gain
/// 1/(1-L) ill-conditioning at low-frequency LC resonances).
fn sweep_compensator_loop_gain(
    net: &Netlist,
    pop: &PopResult,
    source_id: &str,
    output_node: Option<&str>,
    opt: &AcOptions,
) -> Option<AcResult> {
    let comp = net.controls.iter().find_map(|c| match c {
        crate::netlist::ControlBlock::Compensator {
            order,
            omega_i,
            omega_z1,
            omega_p1,
            omega_z2,
            omega_p2,
            ..
        } => Some((*order, *omega_i, *omega_z1, *omega_p1, *omega_z2, *omega_p2)),
        _ => None,
    })?;
    let period = net.switching_period()?;
    let fsw = 1.0 / period;

    // Infer exact steady-state duty cycle D* from comparator switch-off event or compensator steady state
    let mut d_star = pop
        .one_cycle_events
        .iter()
        .find(|ev| ev.kind == "comp" && !ev.to_on)
        .map(|ev| ((ev.time - net.options.t_start) / period).clamp(0.02, 0.98))
        .unwrap_or(0.42);
    if !(d_star > 0.02 && d_star < 0.98) {
        d_star = 0.42;
    }

    // Build open-loop power-stage netlist frozen at D* (same parasitics, ESR/ESL/DCR, i_sat/l_sat).
    // Complementary / multiphase switches keep their relative duty and phase; they are never
    // overwritten with one shared clock.
    let mut ol = net.clone();
    ol.controls.clear();
    if !freeze_switches_open_loop(&mut ol, fsw, d_star) {
        return None;
    }
    let ol_pop = crate::pop::solve_pop_with(&ol, &crate::pop::PopOptions::default());
    if !ol_pop.converged {
        return None;
    }
    let gvd = sweep_control_to_node(&ol, &ol_pop, output_node, opt);
    if !gvd.converged || gvd.points.is_empty() {
        return None;
    }

    // Calibrate exact closed-loop PWM ripple-slope modulator gain Fm (complex gain near crossover)
    // using well-conditioned closed-loop sensitivity where |T| ~ 0.3..3 (no 1/(1-L) ill-conditioning)
    let mut fm_mag = 1.0_f64;
    let mut fm_phase_rad = 0.0_f64;
    let gvr_cal = sweep_vsource_to_node(
        net,
        pop,
        source_id,
        output_node,
        &AcOptions {
            f_start: (fsw * 0.02).max(1000.0),
            f_stop: (fsw * 0.25).max(5000.0),
            points_per_decade: 12,
            ..*opt
        },
    );
    if gvr_cal.converged && !gvr_cal.points.is_empty() {
        let h_fb = infer_feedback_factor(net, source_id);
        let mut best_dist = f64::INFINITY;
        for gp in &gvr_cal.points {
            let l = C64::new(gp.re * h_fb, gp.im * h_fb);
            let den = C64::new(1.0 - l.re, -l.im);
            if den.abs() < 0.25 || l.abs() < 0.15 {
                continue;
            }
            let t_cl = l.div(den);
            let dist = (t_cl.abs().ln()).abs(); // closest to |T| = 1 (0 dB crossover)
            if dist < best_dist {
                // Interpolate Gvd at gp.freq_hz
                if let Some(gvd_pt) = gvd
                    .points
                    .iter()
                    .min_by(|a, b| {
                        (a.freq_hz - gp.freq_hz)
                            .abs()
                            .partial_cmp(&(b.freq_hz - gp.freq_hz).abs())
                            .unwrap_or(std::cmp::Ordering::Equal)
                    })
                {
                    let hc = eval_comp_block_c64(
                        comp.0, comp.1, comp.2, comp.3, comp.4, comp.5, gp.freq_hz,
                    );
                    let t_ideal = hc.mul(C64::new(gvd_pt.re, gvd_pt.im));
                    if t_ideal.abs() > 1e-6 {
                        let ratio = t_cl.div(t_ideal);
                        let m = ratio.abs();
                        let ph = ratio.im.atan2(ratio.re);
                        if m.is_finite() && m > 0.15 && m < 2.0 && ph.abs() < 0.6 {
                            best_dist = dist;
                            fm_mag = m;
                            fm_phase_rad = ph;
                        }
                    }
                }
            }
        }
    }

    let mut t_pts = Vec::with_capacity(gvd.points.len());
    for gp in &gvd.points {
        let hc = eval_comp_block_c64(comp.0, comp.1, comp.2, comp.3, comp.4, comp.5, gp.freq_hz);
        // Scale modulator phase linearly with frequency up to f_cal (pure sampling delay)
        let fm = C64::new(fm_mag * fm_phase_rad.cos(), fm_mag * fm_phase_rad.sin());
        let t = fm.mul(hc).mul(C64::new(gp.re, gp.im));
        t_pts.push(AcPoint {
            freq_hz: gp.freq_hz,
            mag_db: 20.0 * t.abs().max(1e-300).log10(),
            phase_deg: 0.0,
            re: t.re,
            im: t.im,
        });
    }
    let expected = gvd.points.len();
    Some(finalize_points(t_pts, vec![], expected, Some(period)))
}

/// Closed-loop open-loop gain T(jw) extracted via:
///   1) Physical `BodeProbe` + `AcSource` (Middlebrook series injection) if present and selected,
///   2) Exact compensator-break calibration when a `Compensator` block is present,
///   3) Floquet closed-loop sensitivity inversion T = L / (1 - L).
pub fn sweep_loop_gain(net: &Netlist, pop: &PopResult, source_id: &str, opt: &AcOptions) -> AcResult {
    sweep_loop_gain_to_node(net, pop, source_id, None, opt)
}

pub fn sweep_loop_gain_to_node(
    net: &Netlist,
    pop: &PopResult,
    source_id: &str,
    output_node: Option<&str>,
    opt: &AcOptions,
) -> AcResult {
    if pop.converged {
        // Prefer physical BodeProbe + AcSource when explicitly present on the schematic
        if let Some(probe) = net.primary_bode_probe() {
            let source_matches_probe = source_id.is_empty()
                || probe.source.as_deref() == Some(source_id)
                || net.find_ac_source(source_id).is_some();
            if source_matches_probe {
                let res = sweep_bode_probe_loop_gain(net, pop, Some(&probe.id), opt);
                if res.converged {
                    return res;
                }
            }
        }
        if let Some(res) = sweep_compensator_loop_gain(net, pop, source_id, output_node, opt) {
            return res;
        }
    }
    let gvr = sweep_vsource_to_node(net, pop, source_id, output_node, opt);
    if !gvr.converged {
        return gvr;
    }
    let h = infer_feedback_factor(net, source_id);
    let mut diags = gvr.diagnostics.clone();
    let mut t_pts = Vec::with_capacity(gvr.points.len());
    for p in &gvr.points {
        let l = C64::new(p.re * h, p.im * h);
        let mut denom = C64::new(1.0 - l.re, -l.im);
        // Protect high-gain low-frequency inversion (|T| > 35 dB -> L ≈ 1 - j/A) against
        // finite-difference real-part overshoot (l.re = 1 + eps) that would spuriously flip
        // 1 - l.re negative and introduce a -360 deg low-frequency wrap artifact.
        if denom.abs() < 0.05 && denom.re < 0.0 && denom.im > 0.0 {
            denom.re = (l.im * l.im).max(1e-9);
        }
        if denom.abs() < 1e-12 {
            diags.push(Diagnostic::error(
                "AC-LOOP-POLE",
                format!("1 - H*Gvr singular at f={:.2} Hz", p.freq_hz),
            ));
            continue;
        }
        let t = l.div(denom);
        let mag_db = 20.0 * t.abs().max(1e-300).log10();
        t_pts.push(AcPoint {
            freq_hz: p.freq_hz,
            mag_db,
            phase_deg: 0.0,
            re: t.re,
            im: t.im,
        });
    }
    let period = pop.period.or_else(|| net.switching_period());
    finalize_points(t_pts, diags, gvr.points.len(), period)
}

/// Closed-loop reference-to-output (or input-to-output) AC via Vsource perturbation.
pub fn sweep_vsource_to_output(net: &Netlist, pop: &PopResult, source_id: &str, opt: &AcOptions) -> AcResult {
    sweep_vsource_to_node(net, pop, source_id, None, opt)
}

/// Trapezoidal cycle-average of a target node voltage over one triggered switching cycle.
fn cycle_avg_node_voltage(
    net: &Netlist,
    res: &crate::transient::TransientResult,
    probe_idx: Option<usize>,
) -> Option<f64> {
    let n = res.samples.len();
    if n < 2 {
        return None;
    }
    let dt_tot = res.samples[n - 1].t - res.samples[0].t;
    if !(dt_tot > 0.0) {
        return None;
    }
    let mut area = 0.0;
    if let Some(pi) = probe_idx {
        let series = res.probe_series.get(pi)?;
        if series.len() != n {
            return None;
        }
        for i in 0..(n - 1) {
            let dt = res.samples[i + 1].t - res.samples[i].t;
            area += 0.5 * (series[i] + series[i + 1]) * dt;
        }
    } else {
        let _ = net;
        for i in 0..(n - 1) {
            let dt = res.samples[i + 1].t - res.samples[i].t;
            area += 0.5 * (res.samples[i].vout + res.samples[i + 1].vout) * dt;
        }
    }
    Some(area / dt_tot)
}

/// Cycle-averaged Floquet AC sweep for self-oscillating / variable-frequency converters
/// (ACOT, COT, Hysteretic) around their Triggered POP operating point:
///   G(jw) = C_avg * (e^{j*w*T*}*I - Phi_trig)^{-1} * Gamma_v + D_avg
/// Using cycle-averaged output observation captures true ACOT dynamics (ESR zero, modulator
/// phase lag, double-pole near fsw/2) instead of trivially reading the valley-pinned trigger instant.
fn sweep_triggered_vsource_to_node(
    net: &Netlist,
    pop: &PopResult,
    source_id: &str,
    output_node: Option<&str>,
    opt: &AcOptions,
) -> AcResult {
    let fail = |code: &str, msg: String| ac_fail(code, msg);
    let (Some(period), Some(trig)) = (pop.period, pop.trigger) else {
        return fail("AC-NO-TRIGGER", "missing triggered POP metadata".into());
    };
    let exists = net
        .devices
        .iter()
        .any(|d| matches!(d, Device::Vsource { id, .. } if id == source_id));
    if !exists {
        return fail("AC-NO-SOURCE", format!("voltage source '{source_id}' not found"));
    }

    let out_node = output_node
        .and_then(|name| {
            net.node_names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
        })
        .unwrap_or_else(|| net.output_node_index());
    let use_custom_probe = out_node != net.output_node_index();
    let mut eval_net = net.clone();
    let probe_idx = if use_custom_probe {
        eval_net.probes = vec![CompiledProbe {
            name: format!("v({})", eval_net.node_names[out_node]),
            target: ProbeTarget::NodeVoltage(out_node),
        }];
        Some(0)
    } else {
        eval_net.probes.clear();
        None
    };

    let ns = state_dim(&eval_net);
    let x = &pop.steady_state_vec;
    if ns == 0 || x.len() != ns {
        return fail("AC-NO-STATES", "empty dynamic state vector".into());
    }
    let max_dt = (4.0 * period).max(2e-6);

    // Compute (Phi_trig, C_avg) by central difference on each dynamic state
    let mut phi = vec![vec![0.0; ns]; ns];
    let mut c_avg = vec![0.0; ns];
    for j in 0..ns {
        let eps = (1e-5 * x[j].abs()).max(1e-5);
        let mut xp = x.clone();
        xp[j] += eps;
        let mut xm = x.clone();
        xm[j] -= eps;
        let sp = state_from_vec_like(&eval_net, &xp, &pop.steady_state, 0.0);
        let sm = state_from_vec_like(&eval_net, &xm, &pop.steady_state, 0.0);
        let (rp, ep, dtp) = run_transient_until_trigger(&eval_net, sp, max_dt, true, trig);
        let (rm, em, dtm) = run_transient_until_trigger(&eval_net, sm, max_dt, true, trig);
        if !rp.converged || !rm.converged || dtp.is_none() || dtm.is_none() {
            return fail("AC-TRIG-PHI-FAIL", "failed to evaluate triggered monodromy".into());
        }
        let vp = vec_from_state(&eval_net, &ep);
        let vm = vec_from_state(&eval_net, &em);
        for i in 0..ns {
            phi[i][j] = (vp[i] - vm[i]) / (2.0 * eps);
        }
        let Some(ap) = cycle_avg_node_voltage(&eval_net, &rp, probe_idx) else {
            return fail("AC-TRIG-OBS-FAIL", "failed to integrate cycle average".into());
        };
        let Some(am) = cycle_avg_node_voltage(&eval_net, &rm, probe_idx) else {
            return fail("AC-TRIG-OBS-FAIL", "failed to integrate cycle average".into());
        };
        c_avg[j] = (ap - am) / (2.0 * eps);
    }

    // Compute (Gamma_v, D_avg) by central difference on source_id
    let delta = 1e-4_f64;
    let mut np = eval_net.clone();
    let mut nm = eval_net.clone();
    for d in &mut np.devices {
        if let Device::Vsource { id, waveform, .. } = d {
            if id == source_id {
                waveform.offset_by(delta);
            }
        }
    }
    for d in &mut nm.devices {
        if let Device::Vsource { id, waveform, .. } = d {
            if id == source_id {
                waveform.offset_by(-delta);
            }
        }
    }
    let sp = state_from_vec_like(&np, x, &pop.steady_state, 0.0);
    let sm = state_from_vec_like(&nm, x, &pop.steady_state, 0.0);
    let (rp, ep, dtp) = run_transient_until_trigger(&np, sp, max_dt, true, trig);
    let (rm, em, dtm) = run_transient_until_trigger(&nm, sm, max_dt, true, trig);
    if !rp.converged || !rm.converged || dtp.is_none() || dtm.is_none() {
        return fail("AC-GAMMA-V-FAIL", "failed to evaluate triggered Gamma_v".into());
    }
    let vp = vec_from_state(&np, &ep);
    let vm = vec_from_state(&nm, &em);
    let gamma: Vec<f64> = vp
        .iter()
        .zip(&vm)
        .map(|(a, b)| (a - b) / (2.0 * delta))
        .collect();
    let Some(ap) = cycle_avg_node_voltage(&np, &rp, probe_idx) else {
        return fail("AC-TRIG-OBS-FAIL", "failed to integrate Gamma_v cycle average".into());
    };
    let Some(am) = cycle_avg_node_voltage(&nm, &rm, probe_idx) else {
        return fail("AC-TRIG-OBS-FAIL", "failed to integrate Gamma_v cycle average".into());
    };
    let d_avg = (ap - am) / (2.0 * delta);

    let mut diagnostics = Vec::new();
    let npts = ((opt.f_stop / opt.f_start).log10() * opt.points_per_decade as f64).round() as usize + 1;
    let mut pts: Vec<AcPoint> = Vec::with_capacity(npts);
    for k in 0..npts {
        let f = opt.f_start * 10.0_f64.powf(k as f64 / opt.points_per_decade as f64);
        let th = 2.0 * std::f64::consts::PI * f * period;
        let z = C64::new(th.cos(), th.sin());
        let mut a = vec![vec![C64::default(); ns]; ns];
        for i in 0..ns {
            for j in 0..ns {
                a[i][j] = C64::new(-phi[i][j], 0.0);
            }
            a[i][i] = a[i][i].add(z);
        }
        let b: Vec<C64> = gamma.iter().map(|g| C64::new(*g, 0.0)).collect();
        let Some(xh) = csolve(a, b) else {
            diagnostics.push(Diagnostic::error("AC-SINGULAR", format!("singular at f={f}")));
            continue;
        };
        let mut g = C64::new(d_avg, 0.0);
        for j in 0..ns {
            g = g.add(C64::new(c_avg[j] * xh[j].re, c_avg[j] * xh[j].im));
        }
        pts.push(AcPoint {
            freq_hz: f,
            mag_db: 20.0 * g.abs().max(1e-300).log10(),
            phase_deg: 0.0,
            re: g.re,
            im: g.im,
        });
    }
    finalize_points(pts, diagnostics, npts, Some(period))
}

#[derive(Clone, Copy)]
enum AcStimulus<'a> {
    Vsource(&'a str),
    Isource(&'a str),
}

struct CycleAvgModel {
    period: f64,
    phi: Vec<Vec<f64>>,
    gamma: Vec<f64>,
    c_rows: Vec<Vec<f64>>,
    d_vec: Vec<f64>,
}

fn probe_target_from_signal_ref(net: &Netlist, r: SignalRef) -> Option<ProbeTarget> {
    match r {
        SignalRef::Node(n) => Some(ProbeTarget::NodeVoltage(n)),
        SignalRef::Signal(s) => Some(ProbeTarget::SignalValue(s)),
        SignalRef::BranchCurrent(b) => net
            .devices
            .iter()
            .position(|d| match d {
                Device::Inductor { branch, .. }
                | Device::Vsource { branch, .. }
                | Device::Vcvs { branch, .. }
                | Device::IdealTransformer { branch, .. } => *branch == b,
                _ => false,
            })
            .map(ProbeTarget::DeviceCurrent),
    }
}

fn eval_cycle_avg_model(
    base_net: &Netlist,
    pop: &PopResult,
    stimulus: AcStimulus<'_>,
    targets: &[ProbeTarget],
    delta: f64,
) -> Result<CycleAvgModel, (&'static str, String)> {
    let period = pop
        .period
        .or_else(|| base_net.switching_period())
        .ok_or(("AC-NO-PERIOD", "no switching period available".to_string()))?;
    let mut eval_net = base_net.clone();
    eval_net.probes = targets
        .iter()
        .enumerate()
        .map(|(i, t)| CompiledProbe {
            name: format!("__ac_obs_{i}"),
            target: t.clone(),
        })
        .collect();

    let ns = state_dim(&eval_net);
    let x = &pop.steady_state_vec;
    if ns == 0 || x.len() != ns {
        return Err(("AC-NO-STATES", "empty dynamic state vector".into()));
    }
    let mut template_st = pop.steady_state.clone();
    if template_st.diode_on.len() < eval_net.devices.len() {
        template_st.diode_on.resize(eval_net.devices.len(), false);
    }
    if template_st.switch_on.len() < eval_net.devices.len() {
        template_st.switch_on.resize(eval_net.devices.len(), false);
    }

    let t0 = if pop.triggered {
        0.0
    } else {
        eval_net.options.t_start
    };
    let max_dt = (4.0 * period).max(2e-6);

    let run_one = |n: &Netlist, xv: &[f64]| -> Result<(Vec<f64>, Vec<f64>), (&'static str, String)> {
        let st = state_from_vec_like(n, xv, &template_st, t0);
        let (res, end_st) = if let (true, Some(trig)) = (pop.triggered, pop.trigger) {
            let (r, e, dt) = run_transient_until_trigger(n, st, max_dt, true, trig);
            if !r.converged || dt.is_none() {
                return Err(("AC-TRIG-FAIL", "failed to complete triggered AC cycle".into()));
            }
            (r, e)
        } else {
            let (r, e) = run_transient_from(n, st, t0 + period, true);
            if !r.converged {
                return Err(("AC-CYCLE-FAIL", "failed to complete fixed-clock AC cycle".into()));
            }
            (r, e)
        };
        let mut avgs = Vec::with_capacity(targets.len());
        for pi in 0..targets.len() {
            let avg = cycle_avg_node_voltage(n, &res, Some(pi))
                .ok_or(("AC-OBS-FAIL", "failed to integrate cycle average".to_string()))?;
            avgs.push(avg);
        }
        Ok((vec_from_state(n, &end_st), avgs))
    };

    let mut phi = vec![vec![0.0; ns]; ns];
    let mut c_rows = vec![vec![0.0; ns]; targets.len()];
    for j in 0..ns {
        let eps = (1e-5 * x[j].abs()).max(1e-5);
        let mut xp = x.clone();
        xp[j] += eps;
        let mut xm = x.clone();
        xm[j] -= eps;
        let (vp, ap) = run_one(&eval_net, &xp)?;
        let (vm, am) = run_one(&eval_net, &xm)?;
        for i in 0..ns {
            phi[i][j] = (vp[i] - vm[i]) / (2.0 * eps);
        }
        for k in 0..targets.len() {
            c_rows[k][j] = (ap[k] - am[k]) / (2.0 * eps);
        }
    }

    let mut np = eval_net.clone();
    let mut nm = eval_net.clone();
    let mut found_src = false;
    match stimulus {
        AcStimulus::Vsource(sid) => {
            for d in &mut np.devices {
                if let Device::Vsource { id, waveform, .. } = d {
                    if id == sid {
                        waveform.offset_by(delta);
                        found_src = true;
                    }
                }
            }
            for d in &mut nm.devices {
                if let Device::Vsource { id, waveform, .. } = d {
                    if id == sid {
                        waveform.offset_by(-delta);
                    }
                }
            }
        }
        AcStimulus::Isource(sid) => {
            for d in &mut np.devices {
                if let Device::Isource { id, waveform, .. } = d {
                    if id == sid {
                        waveform.offset_by(delta);
                        found_src = true;
                    }
                }
            }
            for d in &mut nm.devices {
                if let Device::Isource { id, waveform, .. } = d {
                    if id == sid {
                        waveform.offset_by(-delta);
                    }
                }
            }
        }
    }
    if !found_src {
        return Err(("AC-NO-SOURCE", "AC stimulus source not found in netlist".into()));
    }

    let (vp, ap) = run_one(&np, x)?;
    let (vm, am) = run_one(&nm, x)?;
    let gamma: Vec<f64> = vp.iter().zip(&vm).map(|(a, b)| (a - b) / (2.0 * delta)).collect();
    let d_vec: Vec<f64> = ap.iter().zip(&am).map(|(a, b)| (a - b) / (2.0 * delta)).collect();

    Ok(CycleAvgModel {
        period,
        phi,
        gamma,
        c_rows,
        d_vec,
    })
}

fn eval_model_at_freq(model: &CycleAvgModel, f: f64) -> Option<Vec<C64>> {
    let ns = model.gamma.len();
    let th = 2.0 * std::f64::consts::PI * f * model.period;
    let z = C64::new(th.cos(), th.sin());
    let mut a = vec![vec![C64::default(); ns]; ns];
    for i in 0..ns {
        for j in 0..ns {
            a[i][j] = C64::new(-model.phi[i][j], 0.0);
        }
        a[i][i] = a[i][i].add(z);
    }
    let b: Vec<C64> = model.gamma.iter().map(|g| C64::new(*g, 0.0)).collect();
    let xh = csolve(a, b)?;
    let mut ys = Vec::with_capacity(model.c_rows.len());
    for (row, &d) in model.c_rows.iter().zip(&model.d_vec) {
        let mut g = C64::new(d, 0.0);
        for j in 0..ns {
            g = g.add(C64::new(row[j] * xh[j].re, row[j] * xh[j].im));
        }
        ys.push(g);
    }
    Some(ys)
}

/// Physical Middlebrook / SIMPLIS `BODE_PROBE2` + `AC_SOURCE` loop-gain extraction:
///   T(jw) = - Y_num(jw) / Y_den(jw)
/// Works uniformly across Voltage Mode, PCMC, and self-oscillating Triggered POP (ACOT/COT),
/// with zero dependence on 1/(1-L) inversion or AC source polarity.
pub fn sweep_bode_probe_loop_gain(
    net: &Netlist,
    pop: &PopResult,
    probe_id: Option<&str>,
    opt: &AcOptions,
) -> AcResult {
    if !pop.converged {
        return ac_fail("AC-NO-POP", "POP is not converged");
    }
    let probe = match probe_id {
        Some(id) if !id.is_empty() => net.find_bode_probe(id),
        _ => net.primary_bode_probe(),
    };
    let Some(probe) = probe else {
        return ac_fail("AC-NO-PROBE", "no bode_probe element found in schematic");
    };
    let src_id = probe
        .source
        .clone()
        .or_else(|| net.ac_sources.first().map(|s| s.id.clone()));
    let Some(src_id) = src_id else {
        return ac_fail(
            "AC-NO-SOURCE",
            format!("bode_probe '{}' requires an ac_source injection element", probe.id),
        );
    };
    let is_current = net
        .find_ac_source(&src_id)
        .map(|s| s.is_current)
        .unwrap_or_else(|| {
            net.devices
                .iter()
                .any(|d| matches!(d, Device::Isource { id, .. } if id == &src_id))
        });
    let stim = if is_current {
        AcStimulus::Isource(&src_id)
    } else {
        AcStimulus::Vsource(&src_id)
    };
    let Some(t_num) = probe_target_from_signal_ref(net, probe.num) else {
        return ac_fail("AC-BAD-PROBE", format!("cannot resolve numerator '{}'", probe.num_name));
    };
    let Some(t_den) = probe_target_from_signal_ref(net, probe.den) else {
        return ac_fail("AC-BAD-PROBE", format!("cannot resolve denominator '{}'", probe.den_name));
    };
    let model = match eval_cycle_avg_model(net, pop, stim, &[t_num, t_den], 1e-4) {
        Ok(m) => m,
        Err((c, msg)) => return ac_fail(c, msg),
    };
    let mut diagnostics = Vec::new();
    let npts = ((opt.f_stop / opt.f_start).log10() * opt.points_per_decade as f64).round() as usize + 1;
    let mut pts = Vec::with_capacity(npts);
    for k in 0..npts {
        let f = opt.f_start * 10.0_f64.powf(k as f64 / opt.points_per_decade as f64);
        let Some(ys) = eval_model_at_freq(&model, f) else {
            diagnostics.push(Diagnostic::error("AC-SINGULAR", format!("singular at f={f}")));
            continue;
        };
        let v_num = ys[0];
        let v_den = ys[1];
        if v_den.abs() < 1e-12 {
            diagnostics.push(Diagnostic::error(
                "AC-LOOP-DEN-ZERO",
                format!("bode_probe denominator near zero at f={f:.2} Hz"),
            ));
            continue;
        }
        // T(jw) = - V_num(jw) / V_den(jw)
        let neg_num = C64::new(-v_num.re, -v_num.im);
        let t = neg_num.div(v_den);
        pts.push(AcPoint {
            freq_hz: f,
            mag_db: 20.0 * t.abs().max(1e-300).log10(),
            phase_deg: 0.0,
            re: t.re,
            im: t.im,
        });
    }
    finalize_points(pts, diagnostics, npts, Some(model.period))
}

/// Audio Susceptibility (Line-to-Output Transfer Function) G_vg(jw) = V_out(jw) / V_in(jw).
pub fn sweep_audio_susceptibility(
    net: &Netlist,
    pop: &PopResult,
    source_id: Option<&str>,
    output_node: Option<&str>,
    opt: &AcOptions,
) -> AcResult {
    if !pop.converged {
        return ac_fail("AC-NO-POP", "POP is not converged");
    }
    let vin_id = source_id
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| net.input_vsource_id());
    let Some(vin_id) = vin_id else {
        return ac_fail("AC-NO-VIN", "no input voltage source found for Gvg sweep");
    };
    let out_node = output_node
        .and_then(|name| {
            net.node_names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
        })
        .unwrap_or_else(|| net.output_node_index());
    let model = match eval_cycle_avg_model(
        net,
        pop,
        AcStimulus::Vsource(&vin_id),
        &[ProbeTarget::NodeVoltage(out_node)],
        1e-3,
    ) {
        Ok(m) => m,
        Err((c, msg)) => return ac_fail(c, msg),
    };
    let mut diagnostics = Vec::new();
    let npts = ((opt.f_stop / opt.f_start).log10() * opt.points_per_decade as f64).round() as usize + 1;
    let mut pts = Vec::with_capacity(npts);
    for k in 0..npts {
        let f = opt.f_start * 10.0_f64.powf(k as f64 / opt.points_per_decade as f64);
        let Some(ys) = eval_model_at_freq(&model, f) else {
            diagnostics.push(Diagnostic::error("AC-SINGULAR", format!("singular at f={f}")));
            continue;
        };
        let g = ys[0];
        pts.push(AcPoint {
            freq_hz: f,
            mag_db: 20.0 * g.abs().max(1e-300).log10(),
            phase_deg: 0.0,
            re: g.re,
            im: g.im,
        });
    }
    finalize_points(pts, diagnostics, npts, Some(model.period))
}

/// Output Impedance Z_out(jw) = - V_out(jw) / I_load(jw) (magnitude in dB-Ohm).
/// Uses an explicit current source (`ac_source` with `sourceType: "current"` or `isource`)
/// if provided, or injects a virtual 0 A current perturbation at `output_node -> ground`.
pub fn sweep_output_impedance(
    net: &Netlist,
    pop: &PopResult,
    source_id: Option<&str>,
    output_node: Option<&str>,
    opt: &AcOptions,
) -> AcResult {
    if !pop.converged {
        return ac_fail("AC-NO-POP", "POP is not converged");
    }
    let out_node = output_node
        .and_then(|name| {
            net.node_names
                .iter()
                .position(|n| n.eq_ignore_ascii_case(name))
        })
        .unwrap_or_else(|| net.output_node_index());

    // Look for a matching existing current source (explicit current AcSource or named Isource)
    let existing_isrc = source_id.filter(|s| !s.is_empty()).and_then(|sid| {
        net.devices.iter().find_map(|d| match d {
            Device::Isource { id, a, b, .. } if id == sid => Some((id.clone(), *a, *b)),
            _ => None,
        })
    }).or_else(|| {
        net.ac_sources.iter().find_map(|s| {
            if s.is_current && (s.p == out_node || s.n == out_node) {
                Some((s.id.clone(), s.p, s.n))
            } else {
                None
            }
        })
    });

    let mut z_net = net.clone();
    let (inj_id, sign) = if let Some((id, a, b)) = existing_isrc {
        // MNA Isource draws +I out of `a` into `b`: if `a == out_node`, dV = -Z*dI => sign = -1.
        let sgn = if b == out_node && a == net.ground {
            1.0
        } else {
            -1.0
        };
        (id, sgn)
    } else {
        let virt_id = "__zout_inj".to_string();
        z_net.devices.push(Device::Isource {
            id: virt_id.clone(),
            a: out_node,
            b: z_net.ground,
            waveform: WaveformSpec::Dc(0.0),
        });
        (virt_id, -1.0)
    };

    let model = match eval_cycle_avg_model(
        &z_net,
        pop,
        AcStimulus::Isource(&inj_id),
        &[ProbeTarget::NodeVoltage(out_node)],
        1e-3,
    ) {
        Ok(m) => m,
        Err((c, msg)) => return ac_fail(c, msg),
    };
    let mut diagnostics = Vec::new();
    let npts = ((opt.f_stop / opt.f_start).log10() * opt.points_per_decade as f64).round() as usize + 1;
    let mut pts = Vec::with_capacity(npts);
    for k in 0..npts {
        let f = opt.f_start * 10.0_f64.powf(k as f64 / opt.points_per_decade as f64);
        let Some(ys) = eval_model_at_freq(&model, f) else {
            diagnostics.push(Diagnostic::error("AC-SINGULAR", format!("singular at f={f}")));
            continue;
        };
        let z = C64::new(sign * ys[0].re, sign * ys[0].im);
        pts.push(AcPoint {
            freq_hz: f,
            mag_db: 20.0 * z.abs().max(1e-300).log10(),
            phase_deg: 0.0,
            re: z.re,
            im: z.im,
        });
    }
    finalize_points(pts, diagnostics, npts, Some(model.period))
}

pub fn sweep_vsource_to_node(
    net: &Netlist,
    pop: &PopResult,
    source_id: &str,
    output_node: Option<&str>,
    opt: &AcOptions,
) -> AcResult {
    if !pop.converged {
        return ac_fail("AC-NO-POP", "POP is not converged");
    }
    if pop.triggered {
        return sweep_triggered_vsource_to_node(net, pop, source_id, output_node, opt);
    }
    let delta = 1e-4_f64;
    let Some(gamma) = gamma_vsource(net, pop, source_id, delta) else {
        return ac_fail("AC-GAMMA-V-FAIL", "failed to evaluate Gamma_v");
    };
    sweep_from_gamma(net, pop, gamma, opt, output_node)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::netlist::Netlist;
    use velopwl_ir::CircuitIR;

    fn complementary_net() -> Netlist {
        let ir: CircuitIR = serde_json::from_str(
            r#"{
              "schemaVersion": "0.1.0",
              "nodes": ["gnd", "vin", "sw", "vout"],
              "ground": "gnd",
              "elements": [
                {"id": "V1", "kind": "vsource", "p": "vin", "n": "gnd",
                 "waveform": {"type": "dc", "value": 12.0}},
                {"id": "S_HI", "kind": "pwl_switch", "p": "vin", "n": "sw",
                 "on": {"r": 0.02}, "off": {"r": 1e7},
                 "control": {"type": "clock", "freq": 200000.0, "duty": 0.40, "phaseDeg": 0.0}},
                {"id": "S_LO", "kind": "pwl_switch", "p": "sw", "n": "gnd",
                 "on": {"r": 0.02}, "off": {"r": 1e7},
                 "control": {"type": "clock", "freq": 200000.0, "duty": 0.60, "phaseDeg": 144.0}},
                {"id": "L1", "kind": "inductor", "p": "sw", "n": "vout", "l": 47e-6},
                {"id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": 220e-6},
                {"id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": 5.0}
              ],
              "analyses": [{"id": "tran", "kind": "transient", "tEnd": 1e-4}]
            }"#,
        )
        .unwrap();
        Netlist::from_ir(&ir).unwrap()
    }

    fn clocks(net: &Netlist) -> Vec<(String, f64, f64)> {
        net.devices
            .iter()
            .filter_map(|d| {
                if let Device::PwlSwitch {
                    id,
                    control: SwitchControlSpec::Clock(clock),
                    ..
                } = d
                {
                    Some((id.clone(), clock.duty, clock.phase))
                } else {
                    None
                }
            })
            .collect()
    }

    #[test]
    fn net_with_duty_perturbs_control_switch_and_keeps_complement() {
        let net = complementary_net();
        let before = clocks(&net);
        assert_eq!(before.len(), 2);
        let perturbed = net_with_duty(&net, 0.41);
        let after = clocks(&perturbed);
        let hi = after.iter().find(|c| c.0 == "S_HI").unwrap();
        let lo = after.iter().find(|c| c.0 == "S_LO").unwrap();
        assert!((hi.1 - 0.41).abs() < 1e-12, "high-side duty {}", hi.1);
        assert!((lo.1 - 0.59).abs() < 1e-12, "low-side duty {}", lo.1);
        assert!((hi.2 - before[0].2).abs() < 1e-18);
        let period = 1.0 / 200_000.0;
        assert!(
            (lo.2 - (before[1].2 + 0.01 * period)).abs() < 1e-15,
            "complementary phase must track the control turn-off, got {}",
            lo.2
        );
        assert!((hi.1 + lo.1 - 1.0).abs() < 1e-12);
    }

    #[test]
    fn freeze_open_loop_keeps_half_bridge_complementary() {
        let mut net = complementary_net();
        assert!(freeze_switches_open_loop(&mut net, 200_000.0, 0.42));
        let after = clocks(&net);
        let hi = after.iter().find(|c| c.0 == "S_HI").unwrap();
        let lo = after.iter().find(|c| c.0 == "S_LO").unwrap();
        assert!((hi.1 - 0.42).abs() < 1e-9, "HS duty {}", hi.1);
        assert!((lo.1 - 0.58).abs() < 1e-9, "LS duty {}", lo.1);
        assert!((lo.2 - hi.2 - 0.42 / 200_000.0).abs() < 1e-12);
    }
}
