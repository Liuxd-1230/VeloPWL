//! PWL curve primitives (IR-level data, no solver algorithm here).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq)]
pub struct PwlPoint {
    pub x: f64,
    pub y: f64,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Extrapolation {
    Linear,
    Clamp,
    Error,
}

impl Default for Extrapolation {
    fn default() -> Self {
        Self::Linear
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct PwlCurve {
    pub points: Vec<PwlPoint>,
    #[serde(default)]
    pub extrapolation: Extrapolation,
}

impl PwlCurve {
    /// Validate strict monotonicity of x.
    pub fn validate(&self) -> Result<(), String> {
        if self.points.is_empty() {
            return Err("PwlCurve must have at least one point".to_string());
        }
        for w in self.points.windows(2) {
            if !(w[1].x > w[0].x) {
                return Err(format!(
                    "PwlCurve x must be strictly increasing: {} then {}",
                    w[0].x, w[1].x
                ));
            }
        }
        Ok(())
    }

    /// Evaluate y and slope at x (linear interpolation; extrapolation per policy).
    pub fn eval(&self, x: f64) -> Option<(f64, f64)> {
        if self.points.is_empty() || !x.is_finite() {
            return None;
        }
        if self.points.len() == 1 {
            return Some((self.points[0].y, 0.0));
        }
        let pts = &self.points;
        if x < pts[0].x {
            return match self.extrapolation {
                Extrapolation::Clamp => Some((pts[0].y, 0.0)),
                Extrapolation::Error => None,
                Extrapolation::Linear => {
                    let s = (pts[1].y - pts[0].y) / (pts[1].x - pts[0].x);
                    Some((pts[0].y + s * (x - pts[0].x), s))
                }
            };
        }
        let last = pts.len() - 1;
        if x > pts[last].x {
            return match self.extrapolation {
                Extrapolation::Clamp => Some((pts[last].y, 0.0)),
                Extrapolation::Error => None,
                Extrapolation::Linear => {
                    let s = (pts[last].y - pts[last - 1].y) / (pts[last].x - pts[last - 1].x);
                    Some((pts[last].y + s * (x - pts[last].x), s))
                }
            };
        }
        let mut i = 0usize;
        while i + 1 < pts.len() && x > pts[i + 1].x {
            i += 1;
        }
        let s = (pts[i + 1].y - pts[i].y) / (pts[i + 1].x - pts[i].x);
        Some((pts[i].y + s * (x - pts[i].x), s))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_curve_has_no_value() {
        let curve = PwlCurve {
            points: vec![],
            extrapolation: Extrapolation::Linear,
        };
        assert_eq!(curve.eval(0.0), None);
    }
}
