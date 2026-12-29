//! BE / TR companion helpers for C and L (all formulas under the common convention i = G v − Ieq).

use crate::netlist::IntegrationMethod;

/// Returns (G, Ieq) for a capacitor branch: i_{k+1} = G v_{k+1} − Ieq.
/// BE: G=C/h, Ieq=(C/h) v_prev.  TR: G=2C/h, Ieq=(2C/h) v_prev + i_prev.
pub fn cap_companion(c: f64, h: f64, method: IntegrationMethod, v_prev: f64, i_prev: f64) -> (f64, f64) {
    match method {
        IntegrationMethod::BackwardEuler => (c / h, (c / h) * v_prev),
        IntegrationMethod::Trapezoidal => (2.0 * c / h, (2.0 * c / h) * v_prev + i_prev),
    }
}

/// Current implied by the accepted step: exact history recomputation after acceptance.
pub fn cap_current(c: f64, h: f64, method: IntegrationMethod, v_new: f64, v_prev: f64, i_prev: f64) -> f64 {
    match method {
        IntegrationMethod::BackwardEuler => (c / h) * (v_new - v_prev),
        IntegrationMethod::Trapezoidal => (2.0 * c / h) * (v_new - v_prev) - i_prev,
    }
}

/// Inductor branch equation: v1 − v2 − leff*i = rhs.
/// BE: leff=L/h, rhs=−(L/h) i_prev;  TR: leff=2L/h, rhs=−(2L/h)i_prev − v_prev.
pub fn ind_branch_terms(l: f64, h: f64, method: IntegrationMethod, i_prev: f64, v_prev: f64) -> (f64, f64) {
    match method {
        IntegrationMethod::BackwardEuler => (l / h, -(l / h) * i_prev),
        IntegrationMethod::Trapezoidal => (2.0 * l / h, -(2.0 * l / h) * i_prev - v_prev),
    }
}
