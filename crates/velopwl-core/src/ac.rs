//! M2-b: switching-circuit direct AC sweep by Floquet / sampled-data linearization.

use crate::netlist::{Device, Netlist, SwitchControlSpec};
use crate::pop::{state_dim, state_from_vec, vec_from_state, PopResult};
use crate::transient::run_transient_from;
use velopwl_ir::Diagnostic;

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
    pub diagnostics: Vec<Diagnostic>,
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

fn duty_of(net: &Netlist) -> Option<f64> {
    net.devices.iter().find_map(|d| {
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
}

fn net_with_duty(net: &Netlist, duty: f64) -> Netlist {
    let mut n = net.clone();
    for d in &mut n.devices {
        if let Device::PwlSwitch {
            control: SwitchControlSpec::Clock(clock),
            ..
        } = d
        {
            clock.duty = duty;
        }
    }
    n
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

fn output_state_index(net: &Netlist) -> Option<usize> {
    let mut k = 0usize;
    for d in &net.devices {
        match d {
            Device::Capacitor { a, b, .. } => {
                if net.node_names[*a] == "vout" || net.node_names[*b] == "vout" {
                    return Some(k);
                }
                k += 1;
            }
            Device::Inductor { .. } => {
                k += 1;
            }
            _ => {}
        }
    }
    None
}

fn interp_log_f(f0: f64, f1: f64, y0: f64, y1: f64, y: f64) -> f64 {
    let t = (y - y0) / (y1 - y0);
    let lf = f0.ln() + t * (f1.ln() - f0.ln());
    lf.exp()
}

fn sweep_from_gamma(net: &Netlist, pop: &PopResult, gamma: Vec<f64>, opt: &AcOptions) -> AcResult {
    let mut diagnostics = Vec::new();
    let ns = state_dim(net);
    let Some(out_idx) = output_state_index(net) else {
        return AcResult {
            converged: false,
            points: vec![],
            dc_gain_db: 0.0,
            fc_hz: None,
            phase_margin_deg: None,
            gain_margin_db: None,
            resonant_peak_hz: None,
            max_mag_db: 0.0,
            diagnostics: vec![Diagnostic::error("AC-NO-OUTPUT", "no output capacitor found")],
        };
    };
    let period = net.switching_period().unwrap();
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
        let g = xh[out_idx];
        let mag = 20.0 * g.abs().max(1e-300).log10();
        pts.push(AcPoint {
            freq_hz: f,
            mag_db: mag,
            phase_deg: 0.0,
            re: g.re,
            im: g.im,
        });
    }
    let mut prev = 0.0_f64;
    for i in 0..pts.len() {
        let mut a = pts[i].im.atan2(pts[i].re).to_degrees();
        if i == 0 {
            prev = a;
            pts[i].phase_deg = a;
            continue;
        }
        while a - prev > 180.0 {
            a -= 360.0;
        }
        while a - prev < -180.0 {
            a += 360.0;
        }
        prev = a;
        pts[i].phase_deg = a;
    }
    let dc_gain_db = pts.first().map(|p| p.mag_db).unwrap_or(0.0);
    let max_mag_db = pts.iter().map(|p| p.mag_db).fold(f64::NEG_INFINITY, f64::max);
    let resonant_peak_hz = pts
        .iter()
        .max_by(|a, b| a.mag_db.partial_cmp(&b.mag_db).unwrap())
        .map(|p| p.freq_hz);
    let mut fc = None;
    let mut pm = None;
    for i in 0..pts.len().saturating_sub(1) {
        let (p0, p1) = (&pts[i], &pts[i + 1]);
        if p0.mag_db >= 0.0 && p1.mag_db < 0.0 {
            let f = interp_log_f(p0.freq_hz, p1.freq_hz, p0.mag_db, p1.mag_db, 0.0);
            let t = -p0.mag_db / (p1.mag_db - p0.mag_db);
            let ph = p0.phase_deg + t * (p1.phase_deg - p0.phase_deg);
            fc = Some(f);
            pm = Some(180.0 + ph);
            break;
        }
    }
    let mut gm = None;
    for i in 0..pts.len().saturating_sub(1) {
        let (p0, p1) = (&pts[i], &pts[i + 1]);
        if p0.phase_deg >= -180.0 && p1.phase_deg < -180.0 {
            let t = (-180.0 - p0.phase_deg) / (p1.phase_deg - p0.phase_deg);
            let m = p0.mag_db + t * (p1.mag_db - p0.mag_db);
            gm = Some(-m);
            break;
        }
    }
    let converged = diagnostics.is_empty() && pts.len() == npts;
    AcResult {
        converged,
        points: pts,
        dc_gain_db,
        fc_hz: fc,
        phase_margin_deg: pm,
        gain_margin_db: gm,
        resonant_peak_hz,
        max_mag_db,
        diagnostics,
    }
}

pub fn sweep_control_to_output(net: &Netlist, pop: &PopResult, opt: &AcOptions) -> AcResult {
    if !pop.converged {
        return AcResult {
            converged: false,
            points: vec![],
            dc_gain_db: 0.0,
            fc_hz: None,
            phase_margin_deg: None,
            gain_margin_db: None,
            resonant_peak_hz: None,
            max_mag_db: 0.0,
            diagnostics: vec![Diagnostic::error("AC-NO-POP", "POP is not converged")],
        };
    }
    let Some(gamma) = gamma_d(net, pop, opt.duty_delta) else {
        return AcResult {
            converged: false,
            points: vec![],
            dc_gain_db: 0.0,
            fc_hz: None,
            phase_margin_deg: None,
            gain_margin_db: None,
            resonant_peak_hz: None,
            max_mag_db: 0.0,
            diagnostics: vec![Diagnostic::error("AC-GAMMA-FAIL", "failed to evaluate Gamma_d")],
        };
    };
    sweep_from_gamma(net, pop, gamma, opt)
}

/// Gamma_v = dP(x*, value of named Vsource)/dV by central difference.
pub fn gamma_vsource(net: &Netlist, pop: &PopResult, source_id: &str, delta: f64) -> Option<Vec<f64>> {
    let period = net.switching_period()?;
    let t0 = net.options.t_start;
    let x = &pop.steady_state_vec;
    let val = net.devices.iter().find_map(|d| {
        if let Device::Vsource { id, value, .. } = d {
            if id == source_id {
                Some(*value)
            } else {
                None
            }
        } else {
            None
        }
    })?;
    let mut np = net.clone();
    let mut nm = net.clone();
    for d in &mut np.devices {
        if let Device::Vsource { id, value, .. } = d {
            if id == source_id {
                *value = val + delta;
            }
        }
    }
    for d in &mut nm.devices {
        if let Device::Vsource { id, value, .. } = d {
            if id == source_id {
                *value = val - delta;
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

/// Closed-loop reference-to-output (or input-to-output) AC via Vsource perturbation.
pub fn sweep_vsource_to_output(net: &Netlist, pop: &PopResult, source_id: &str, opt: &AcOptions) -> AcResult {
    if !pop.converged {
        return AcResult {
            converged: false,
            points: vec![],
            dc_gain_db: 0.0,
            fc_hz: None,
            phase_margin_deg: None,
            gain_margin_db: None,
            resonant_peak_hz: None,
            max_mag_db: 0.0,
            diagnostics: vec![Diagnostic::error("AC-NO-POP", "POP is not converged")],
        };
    }
    let delta = 1e-4_f64;
    let Some(gamma) = gamma_vsource(net, pop, source_id, delta) else {
        return AcResult {
            converged: false,
            points: vec![],
            dc_gain_db: 0.0,
            fc_hz: None,
            phase_margin_deg: None,
            gain_margin_db: None,
            resonant_peak_hz: None,
            max_mag_db: 0.0,
            diagnostics: vec![Diagnostic::error("AC-GAMMA-V-FAIL", "failed to evaluate Gamma_v")],
        };
    };
    sweep_from_gamma(net, pop, gamma, opt)
}
