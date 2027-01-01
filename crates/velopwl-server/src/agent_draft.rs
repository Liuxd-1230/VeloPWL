//! One private circuit per built-in Agent request. Only the requesting editor
//! can accept a proposal. No draft ever publishes on the live canvas channel.
use crate::{diag_json, execute_canvas_tool_sync, AppState};
use serde_json::{json, Value};
use velopwl_ir::CircuitIR;

pub(crate) fn executed(value: &Value) -> bool {
    value.get("error").is_none_or(Value::is_null) && value.get("ok") != Some(&Value::Bool(false))
}

pub(crate) fn topology(value: &Value) -> Option<bool> {
    value
        .get("valid")
        .or_else(|| value.pointer("/simulation/valid"))
        .and_then(Value::as_bool)
}

// A tool whose success replaces the draft with a new document.
pub(crate) fn creates_document(name: &str, value: &Value) -> bool {
    name == "new_schematic" || (name == "run_ptc" &&
        value["toolCalls"].as_array().is_some_and(|calls| calls.iter().any(|n| n=="new_schematic")))
}

// Only trusted solver fields count. Never inspect model-authored PTC result or logs.
pub(crate) type SolverChecks = std::collections::BTreeMap<String, bool>;

pub(crate) fn solver_checks(value: &Value) -> SolverChecks {
    let mut checks = SolverChecks::new();
    if let Some(map) = value["solver_checks"].as_object() {
        for (kind, status) in map {
            if let Some(ok) = status.as_bool() {
                checks.insert(kind.clone(), ok);
            }
        }
    }
    for source in [value, &value["simulation"]] {
        for kind in ["pop", "ac", "transient"] {
            if let Some(ok) = source[kind]["converged"].as_bool() {
                // A missing POP prevents an AC sweep from even starting.
                if kind == "ac" && source["pop"]["converged"] == false &&
                    source["ac"]["diagnostics"].as_array().is_some_and(|d|
                        d.iter().any(|item| item["code"] == "AC-NO-POP")) {
                    continue;
                }
                checks.insert(kind.into(), ok);
            }
        }
    }
    checks
}

pub(crate) fn convergence(value: &Value) -> Option<bool> {
    let checks = solver_checks(value);
    checks.values().copied().reduce(|a,b| a && b).or_else(|| value["converged"].as_bool())
}

pub(crate) struct Draft {
    original: Value,
    new_document: bool,
    pub circuit: CircuitIR,
}

impl Draft {
    pub fn new(circuit: CircuitIR) -> Self {
        Self {
            original: json!(circuit),
            new_document: false,
            circuit,
        }
    }

    // Each tool is a savepoint. A failed script can only mutate its private
    // copy, even if several nested calls had already completed.
    pub fn call(&mut self, name: &str, args: &Value) -> Result<(Value, Vec<Value>), String> {
        let sandbox = AppState::new();
        *sandbox.canvas.write().unwrap() = Some(self.circuit.clone());
        let mut events = sandbox.tx.subscribe();
        let mut value = execute_canvas_tool_sync(&sandbox, name, args)?;
        let mut guides = Vec::new();
        if executed(&value) {
            let next = sandbox.canvas.read().unwrap().clone().ok_or("missing draft")?;
            let creates = creates_document(name, &value);
            for (id, entry) in &self.circuit.layout {
                if !creates && entry.pinned
                    && (json!(next.layout.get(id)) != json!(entry)
                        || !next.elements.iter().any(|el| el.id() == id))
                {
                    return Err(format!("{id} 已固定，不能移动或删除"));
                }
            }
            self.new_document |= creates;
            if json!(next) != json!(self.circuit) {
                let diagnostics = velopwl_ir::validate(&next);
                value["draft_changed"] = json!(true);
                value["valid"] = json!(diagnostics.is_empty());
                value["diagnostics"] = diag_json(&diagnostics);
                self.circuit = next;
            }
            loop {
                let event = match events.try_recv() {
                    Ok(event) => event,
                    Err(tokio::sync::broadcast::error::TryRecvError::Lagged(_)) => continue,
                    Err(_) => break,
                };
                if event["type"] == "ui_guide" {
                    guides.push(event);
                }
            }
        }
        Ok((value, guides))
    }

    // The editor proposes positions only. Apply them to a clone and commit
    // together so a bad final entry cannot leak earlier moves.
    pub fn place(&mut self, tool: &str, args: &Value, mut report: Value) -> Result<Value, String> {
        if let Some(err) = report["error"].as_str() {
            return Err(err.to_owned());
        }
        if tool == "find_placement" {
            return Ok(report);
        }
        if report["blocked"] != false {
            return Err("没有通过检查的布局".into());
        }
        let moves = report["moves"].as_array().ok_or("missing positions")?;
        let mut seen = std::collections::BTreeSet::new();
        let mut next = self.circuit.clone();
        for item in moves {
            let id = item["id"].as_str().ok_or("missing id")?;
            if !seen.insert(id)
                || !next.elements.iter().any(|el| el.id() == id)
                || (tool == "place_relative" && args["id"] != id)
                || next.layout.get(id).is_some_and(|l| l.pinned)
            {
                return Err(format!("不能移动 {id}"));
            }
            let coord = |key: &str| {
                item[key]
                    .as_f64()
                    .filter(|x| x.is_finite() && x.abs() <= 1_000_000. && x % 8. == 0.)
                    .ok_or("坐标必须在网格上")
            };
            let entry = next.layout.entry(id.into()).or_default();
            entry.x = Some(coord("x")?);
            entry.y = Some(coord("y")?);
        }
        if json!(next.layout) != json!(self.circuit.layout) {
            self.circuit = next;
            report["draft_changed"] = json!(true);
        }
        report["valid"] = json!(velopwl_ir::validate(&self.circuit).is_empty());
        Ok(report)
    }

    pub fn proposal(&self) -> Option<Value> {
        let next = json!(self.circuit);
        if self.original == next {
            return None;
        }
        let diagnostics = velopwl_ir::validate(&self.circuit);
        // Send the changed keys so serde defaults and omitted empty fields
        // don't overwrite untouched browser state.
        let mut keys = std::collections::BTreeSet::new();
        for obj in [&self.original, &next] {
            keys.extend(
                obj.as_object()?
                    .keys()
                    .filter(|k| self.original.get(*k) != next.get(*k)),
            );
        }
        Some(json!({
            "circuit": next, "changed": keys, "new_document":self.new_document,
            "valid": diagnostics.is_empty(), "diagnostics": diag_json(&diagnostics)
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v2cot_starts_and_locks() {
        let mut d=draft();
        let (v,_)=d.call("new_schematic",&json!({"template":"v2cot","name":"V²-COT"})).unwrap();
        let pop=&v["simulation"]["pop"];
        assert_eq!(v["simulation"]["ac"]["converged"],true);
        assert!((190_000.0..210_000.0).contains(&pop["switchingFreqHz"].as_f64().unwrap()));
        assert_eq!(pop["converged"],true);
        assert_eq!(pop["triggered"],true);
        assert!((4.95..5.05).contains(&pop["metrics"]["vout_avg"].as_f64().unwrap()));
    }

    #[test]
    fn new_documents_are_distinct_even_inside_scripts() {
        for (name,args) in [
            ("new_schematic",json!({"template":"buck_ol","name":"second"})),
            ("run_ptc",json!({"code":"return velopwl.newSchematic('buck_ol','second');"})),
        ] {
            let mut d=draft();
            d.call(name,&args).unwrap();
            assert_eq!(d.proposal().unwrap()["new_document"],true);
        }
    }

    #[test]
    fn placement_is_atomic_and_pins_survive_scripts() {
        let mut d = draft();
        d.circuit.layout.entry("L1".into()).or_default().pinned = true;
        let before = json!(d.circuit);
        let moves = json!({"blocked":false,"moves":[{"id":"C1","x":16,"y":32},{"id":"L1","x":16,"y":8}]});
        assert!(d.place("optimize_layout", &json!({}), moves.clone()).is_err());
        assert!(d.place("place_relative", &json!({"id":"L1"}), moves).is_err());
        assert!(d
            .call(
                "run_ptc",
                &json!({"code":"return velopwl.call('transform_element',{id:'L1',x:24,y:48});"})
            )
            .is_err());
        assert_eq!(json!(d.circuit), before);
        d.place(
            "place_relative",
            &json!({"id":"C1"}),
            json!({"blocked":false,"moves":[{"id":"C1","x":16,"y":32}]}),
        )
        .unwrap();
        assert_eq!(d.circuit.layout["C1"].x, Some(16.));
        assert_eq!(json!(d.circuit.elements), before["elements"]);
    }

    #[test]
    fn checks_every_solver_but_ignores_script_return_values() {
        assert_eq!(
            convergence(&json!({"pop":{"converged":true},"ac":{"converged":false}})),
            Some(false)
        );
        assert_eq!(
            convergence(&json!({"simulation":{"transient":{"converged":true}}})),
            Some(true)
        );
        assert_eq!(convergence(&json!({"result":{"converged":true}})), None);
    }

    fn draft() -> Draft {
        Draft::new(velopwl_ir::edit::new_schematic("buck_ol", "original"))
    }

    #[test]
    fn null_error_is_a_success_and_read_only_calls_do_not_propose() {
        let mut d = draft();
        let (v, _) = d.call("run_ptc", &json!({"code":"return 42;"})).unwrap();
        assert!(executed(&v));
        assert_eq!(v["result"], 42.0);
        assert!(d.proposal().is_none());
    }

    #[test]
    fn invalid_topology_is_explicit_and_never_reaches_live_canvas() {
        let live = AppState::new();
        let mut rx = live.tx.subscribe();
        let mut d = draft();
        *live.canvas.write().unwrap() = Some(d.circuit.clone());
        let (v, _) = d
            .call(
                "set_schematic",
                &json!({"circuit":{
                    "elements":[{"id":"R1","kind":"resistor","p":"a","n":"b","r":10}],
                    "nodes":["a","b","gnd"],"analyses":[]
                }}),
            )
            .unwrap();
        assert_eq!(topology(&v), Some(false));
        assert_eq!(d.proposal().unwrap()["valid"], false);
        assert_eq!(
            live.canvas.read().unwrap().as_ref().unwrap().meta.name,
            "original"
        );
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn nested_write_then_exception_preserves_prior_savepoint() {
        let mut d = draft();
        d.call(
            "set_regions",
            &json!({"regions":[{"id":"l","name":"Filter","members":["L1"]}]}),
        )
        .unwrap();
        let before = d.proposal().unwrap();
        assert_eq!(before["changed"], json!(["regions"]));
        let (v, guides) = d
            .call(
                "run_ptc",
                &json!({"code":
                    "velopwl.newSchematic('blank','partial'); throw new Error('intentional');"
                }),
            )
            .unwrap();
        assert!(!executed(&v));
        assert!(guides.is_empty());
        assert_eq!(d.proposal().unwrap(), before);
    }
}
