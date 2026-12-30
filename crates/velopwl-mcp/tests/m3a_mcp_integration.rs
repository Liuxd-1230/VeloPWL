use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Command, Stdio};

fn ccm() -> Value {
    serde_json::from_str(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json")).unwrap()
}

#[test]
fn m3a_tools_definition_has_five_with_schemas() {
    let defs = velopwl_mcp::mcp::tool_definitions();
    assert_eq!(defs.len(), 22);
    for d in &defs {
        assert!(d.get("description").and_then(|x| x.as_str()).unwrap_or("").len() > 5);
        assert!(d
            .get("inputSchema")
            .and_then(|s| s.get("properties"))
            .map(|x| x.is_object())
            .unwrap_or(false));
    }
    let names: Vec<&str> = defs
        .iter()
        .filter_map(|d| d.get("name").and_then(|x| x.as_str()))
        .collect();
    assert!(names.contains(&"validate_circuit") && names.contains(&"sweep_params"));
}

#[test]
fn m3a_handle_initialize_and_errors_without_crash() {
    let init = velopwl_mcp::mcp::handle_line(
        r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}"#,
    )
    .unwrap();
    assert_eq!(init["result"]["protocolVersion"], "2024-11-05");
    assert!(init["result"]["capabilities"]["tools"].is_object());
    assert!(
        velopwl_mcp::mcp::handle_line(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#).is_none()
    );
    let bad = velopwl_mcp::mcp::handle_line("{bad").unwrap();
    assert_eq!(bad["error"]["code"], -32700);
    let unk = velopwl_mcp::mcp::handle_line(r#"{"jsonrpc":"2.0","id":4,"method":"nope"}"#).unwrap();
    assert_eq!(unk["error"]["code"], -32601);
    let p = velopwl_mcp::mcp::handle_line(r#"{"jsonrpc":"2.0","id":5,"method":"ping"}"#).unwrap();
    assert_eq!(p["result"], json!({}));
}

#[test]
fn m3a_handle_tools_call_validate_and_missing_field() {
    let msg = json!({"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"validate_circuit","arguments":{"circuit":ccm()}}});
    let r = velopwl_mcp::mcp::handle_message(&msg).unwrap();
    assert_eq!(r["result"]["isError"], false);
    let txt = r["result"]["content"][0]["text"].as_str().unwrap();
    let obj: Value = serde_json::from_str(txt).unwrap();
    assert_eq!(obj["valid"], true);
    let miss =
        json!({"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_pop","arguments":{}}});
    let rm = velopwl_mcp::mcp::handle_message(&miss).unwrap();
    assert_eq!(rm["result"]["isError"], true);
}

#[test]
fn m3a_subprocess_stdio_smoke() {
    let exe = env!("CARGO_BIN_EXE_velopwl-mcp");
    let mut c = Command::new(exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut sin = c.stdin.take().unwrap();
    let mut rdr = BufReader::new(c.stdout.take().unwrap());
    writeln!(
        sin,
        "{}",
        json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}})
    )
    .unwrap();
    sin.flush().unwrap();
    let mut line = String::new();
    rdr.read_line(&mut line).unwrap();
    let v: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(v["result"]["serverInfo"]["name"], "velopwl-mcp");
    writeln!(
        sin,
        "{}",
        json!({"jsonrpc":"2.0","method":"notifications/initialized"})
    )
    .unwrap();
    writeln!(sin, "{}", json!({"jsonrpc":"2.0","id":2,"method":"tools/list"})).unwrap();
    sin.flush().unwrap();
    line.clear();
    rdr.read_line(&mut line).unwrap();
    let tl: Value = serde_json::from_str(line.trim()).unwrap();
    assert_eq!(tl["result"]["tools"].as_array().unwrap().len(), 22);
    drop(sin);
    let _ = c.wait();
}
