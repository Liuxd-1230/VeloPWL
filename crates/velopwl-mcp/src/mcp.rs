//! Minimal MCP stdio server: newline-delimited JSON-RPC 2.0.
//! stdout is reserved for JSON-RPC frames only; diagnostics go to stderr.

use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};

pub const PROTOCOL_VERSION: &str = "2024-11-05";
pub const SERVER_NAME: &str = "velopwl-mcp";
pub const SERVER_VERSION: &str = "0.1.0";

fn schema_object(props: Value) -> Value {
    json!({
        "$schema": "http://json-schema.org/draft-07/schema#",
        "type": "object",
        "properties": props,
        "anyOf": [{"required": ["circuit"]}, {"required": ["path"]}]
    })
}

pub fn tool_definitions() -> Vec<Value> {
    let common = json!({
        "circuit": {"type": "object", "description": "CircuitIR 0.1.0 JSON object (mutually exclusive with path)"},
        "path": {"type": "string", "description": "Path to a .circuit.json file (mutually exclusive with circuit)"}
    });
    let with = |extra: Value| -> Value {
        let mut p = common.as_object().cloned().unwrap_or_default();
        if let Value::Object(e) = extra {
            for (k, v) in e {
                p.insert(k, v);
            }
        }
        schema_object(Value::Object(p))
    };
    vec![
        json!({
            "name": "validate_circuit",
            "description": "Validate a VeloPWL CircuitIR circuit and return diagnostics plus a structural summary.",
            "inputSchema": with(json!({}))
        }),
        json!({
            "name": "run_transient",
            "description": "Run the event-driven PWL transient solver on a circuit. Optionally returns a uniformly downsampled waveform.",
            "inputSchema": with(json!({
                "max_waveform_points": {"type": "integer", "default": 0, "minimum": 0,
                    "description": "0 = no waveform array; >0 = uniformly downsample to at most this many points"}
            }))
        }),
        json!({
            "name": "run_pop",
            "description": "Solve the periodic operating point (POP) by shooting + damped Newton.",
            "inputSchema": with(json!({
                "tol": {"type": "number", "default": 1e-7},
                "max_iter": {"type": "integer", "default": 30},
                "include_one_cycle": {"type": "boolean", "default": false}
            }))
        }),
        json!({
            "name": "run_ac_bode",
            "description": "Run POP then a direct switching-circuit AC sweep (Floquet/sample-data) for the control-to-output Bode plot.",
            "inputSchema": with(json!({
                "f_start": {"type": "number", "default": 10.0},
                "f_stop": {"type": "number", "default": 50000.0},
                "points_per_decade": {"type": "integer", "default": 60, "minimum": 5},
                "include_points": {"type": "boolean", "default": true}
            }))
        }),
        json!({
            "name": "sweep_params",
            "description": "Parallel (rayon) parameter sweep over a circuit parameter; results are returned in input value order.",
            "inputSchema": with(json!({
                "param": {"type": "string", "description": "Parameter name in CircuitIR.parameters, e.g. Rload or D"},
                "values": {"type": "array", "items": {"type": "number"}, "minItems": 1},
                "analysis": {"type": "string", "enum": ["pop", "ac"], "default": "pop"}
            }))
        }),
        json!({
            "name": "import_model",
            "description": "Import an unencrypted SPICE/SIMPLIS text netlist or fit a DatasheetSpec into VeloPWL elements.",
            "inputSchema": {
                "$schema": "http://json-schema.org/draft-07/schema#", "type": "object",
                "properties": {
                    "mode": {"type": "string", "enum": ["spice", "datasheet"]},
                    "text": {"type": "string"}, "path": {"type": "string"},
                    "spec": {"type": "object", "description": "DatasheetSpec JSON"}
                }, "required": ["mode"]
            }
        }),
    ]
}

fn ok(id: Value, result: Value) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "result": result})
}
fn err(id: Value, code: i64, message: &str) -> Value {
    json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": message}})
}

fn tool_result(v: &Value, is_error: bool) -> Value {
    let text = serde_json::to_string(v).unwrap_or_else(|_| "{}".to_string());
    json!({"content": [{"type": "text", "text": text}], "isError": is_error})
}

fn handle_tools_call(id: Value, params: &Value) -> Value {
    let name = match params.get("name").and_then(|v| v.as_str()) {
        Some(n) => n,
        None => return err(id, -32602, "invalid params: missing tool name"),
    };
    if !crate::tools::TOOL_NAMES.contains(&name) {
        return err(id, -32602, &format!("unknown tool: {name}"));
    }
    let args = params.get("arguments").cloned().unwrap_or_else(|| json!({}));
    let out = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::tools::execute(name, &args)
    }));
    match out {
        Ok(Ok(v)) => ok(id, tool_result(&v, false)),
        Ok(Err(e)) => ok(id, tool_result(&json!({"error": e}), true)),
        Err(_) => ok(id, tool_result(&json!({"error": "tool panicked"}), true)),
    }
}

pub fn handle_message(msg: &Value) -> Option<Value> {
    let obj = match msg.as_object() {
        Some(o) => o,
        None => return Some(err(Value::Null, -32600, "Invalid Request")),
    };
    let has_id = obj.contains_key("id");
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    if obj.get("jsonrpc").and_then(|v| v.as_str()) != Some("2.0") {
        return if has_id {
            Some(err(id, -32600, "Invalid Request: jsonrpc must be 2.0"))
        } else {
            None
        };
    }
    let method = match obj.get("method").and_then(|v| v.as_str()) {
        Some(m) => m,
        None => {
            return if has_id {
                Some(err(id, -32600, "Invalid Request: missing method"))
            } else {
                None
            }
        }
    };
    match method {
        "initialize" => {
            let pv = obj
                .get("params")
                .and_then(|p| p.get("protocolVersion"))
                .and_then(|v| v.as_str())
                .unwrap_or(PROTOCOL_VERSION)
                .to_string();
            let result = json!({
                "protocolVersion": pv, "capabilities": {"tools": {}},
                "serverInfo": {"name": SERVER_NAME, "version": SERVER_VERSION}
            });
            Some(ok(id, result))
        }
        "notifications/initialized" => None,
        "ping" => Some(ok(id, json!({}))),
        "tools/list" => Some(ok(id, json!({"tools": tool_definitions()}))),
        "tools/call" => Some(handle_tools_call(id, obj.get("params").unwrap_or(&Value::Null))),
        _ => {
            if has_id {
                Some(err(id, -32601, &format!("Method not found: {method}")))
            } else {
                None
            }
        }
    }
}

pub fn handle_line(line: &str) -> Option<Value> {
    let text = line.trim();
    if text.is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(text) {
        Ok(v) => handle_message(&v),
        Err(e) => Some(err(Value::Null, -32700, &format!("Parse error: {e}"))),
    }
}

pub fn serve_stdio() -> std::io::Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut out = std::io::BufWriter::new(stdout.lock());
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader.read_line(&mut line)?;
        if n == 0 {
            break;
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| handle_line(&line)));
        let resp = match result {
            Ok(r) => r,
            Err(_) => Some(err(Value::Null, -32603, "Internal error")),
        };
        if let Some(v) = resp {
            writeln!(
                out,
                "{}",
                serde_json::to_string(&v).unwrap_or_else(|_| "{}".to_string())
            )?;
            out.flush()?;
        }
    }
    Ok(())
}
