//! Independent steady-state acceptance. The model supplies a scalar only.
use crate::{make_net, pop_auto};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use velopwl_ir::CircuitIR;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub param: String,
    pub lower: f64,
    pub upper: f64,
    pub v_min: f64,
    pub v_max: f64,
    pub ripple_mv: Option<f64>,
}

impl Target {
    pub fn validate(&self, c: &CircuitIR) -> Result<(), String> {
        if !c.parameters.contains_key(&self.param) || self.param.trim().is_empty() {
            return Err("请选择图纸中已有的参数".into());
        }
        if self.lower >= self.upper || self.v_min > self.v_max || self.ripple_mv.is_some_and(|r| r <= 0.) {
            return Err("请检查参数范围、电压范围和纹波上限".into());
        }
        if !c
            .nodes
            .iter()
            .any(|n| n.eq_ignore_ascii_case("vout") && *n != c.ground)
        {
            return Err("未找到 vout 节点，无法验收".into());
        }
        if !velopwl_ir::validate(c).is_empty() {
            return Err("请先修复电路拓扑".into());
        }
        Ok(())
    }

    pub fn candidate(&self, c: &CircuitIR, args: &Value) -> Result<CircuitIR, String> {
        let value = args["value"]
            .as_f64()
            .filter(|v| v.is_finite())
            .ok_or("请提供数值 value")?;
        if args.as_object().is_none_or(|o| o.len() != 1) || value < self.lower || value > self.upper {
            return Err(format!(
                "只允许调整 {}，范围 {} 至 {}",
                self.param, self.lower, self.upper
            ));
        }
        let mut trial = c.clone();
        *trial.parameters.get_mut(&self.param).ok_or("参数不存在")? = value;
        Ok(trial)
    }

    /// One interpolated trial only when two real POP measurements bracket the goal.
    pub fn interpolate(&self, a: &Value, b: &Value) -> Option<f64> {
        let (x, y) = (a["value"].as_f64()?, b["value"].as_f64()?);
        let (lo, hi) = (a["vout"].as_f64()?, b["vout"].as_f64()?);
        let goal = self.v_min.midpoint(self.v_max);
        if goal <= lo.min(hi) || goal >= lo.max(hi) || (hi - lo).abs() < 1e-12 {
            return None;
        }
        let next = x + (y - x) * ((goal - lo) / (hi - lo));
        (next > x.min(y) && next < x.max(y) && next >= self.lower && next <= self.upper)
            .then_some(next)
    }

    pub fn measure(&self, c: &CircuitIR) -> Result<Value, String> {
        self.validate(c)?;
        let net = make_net(c)?;
        if !net.node_names[net.output_node_index()].eq_ignore_ascii_case("vout") {
            return Err("输出节点与目标不匹配".into());
        }
        let pop = pop_auto(&net);
        let samples = &pop.one_cycle_samples;
        let period = pop.period.or_else(|| net.switching_period());
        let span = samples
            .last()
            .zip(samples.first())
            .map(|(b, a)| b.t - a.t)
            .unwrap_or(0.);
        if !pop.converged
            || !pop.residual_norm.is_finite()
            || samples.len() < 2
            || !period.is_some_and(|t| t > 0. && span >= 0.99 * t)
            || samples.iter().any(|s| !s.t.is_finite() || !s.vout.is_finite())
            || pop.metrics.window_status != "steady_state"
        {
            return Err("没有可靠的周期稳态结果".into());
        }
        let avg = pop.metrics.vout_avg;
        let ripple = 1000. * pop.metrics.vout_ripple_pp;
        if !avg.is_finite() || !ripple.is_finite() || ripple < 0. {
            return Err("稳态测量无效".into());
        }
        let passed = avg >= self.v_min && avg <= self.v_max && self.ripple_mv.is_none_or(|r| ripple <= r);
        Ok(
            json!({"param":self.param,"value":c.parameters[&self.param],"vout":avg,
            "ripple_mv":ripple,"passed":passed,"period_s":period,"samples":samples.len(),
            "residual":pop.residual_norm,"window":"POP","node":"vout"}),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> (CircuitIR, Target) {
        let c =
            serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap();
        (
            c,
            Target {
                param: "D".into(),
                lower: 0.3,
                upper: 0.6,
                v_min: 4.79,
                v_max: 4.8,
                ripple_mv: Some(2.),
            },
        )
    }
    #[test]
    fn independent_measurements_and_bounds() {
        let (mut c, mut t) = fixture();
        assert_eq!(t.measure(&c).unwrap()["passed"], true);
        t.ripple_mv = Some(0.00001);
        assert_eq!(t.measure(&c).unwrap()["passed"], false);
        for bad in [
            json!({"value":0.7}),
            json!({"value":0.45,"param":"Vin"}),
            json!({"value":"0.4"}),
        ] {
            assert!(t.candidate(&c, &bad).is_err());
        }
        let trial = t.candidate(&c, &json!({"value":0.44})).unwrap();
        assert_eq!(json!(trial.elements), json!(c.elements));
        assert_ne!(trial.parameters["D"], c.parameters["D"]);
        c.nodes.retain(|n| n != "vout");
        assert!(t.measure(&c).is_err());
    }
}
