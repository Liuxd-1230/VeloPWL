use serde_json::json;
#[test]
fn m3b_import_model_mcp_tool() {
    let req = json!({"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"import_model","arguments":{"mode":"datasheet","spec":{"kind":"diode","id":"D1","anode":"gnd","cathode":"sw","vf_v":0.3,"if_test_a":1.0,"rd_ohm":0.02,"ir_leak_ua":1.0,"vr_test_v":100.0}}}});
    let r = velopwl_mcp::mcp::handle_message(&req).unwrap();
    assert_eq!(r["result"]["isError"], false);
    let t = r["result"]["content"][0]["text"].as_str().unwrap();
    let o: serde_json::Value = serde_json::from_str(t).unwrap();
    assert_eq!(o["ok"], true);
    assert_eq!(o["elements"].as_array().unwrap().len(), 1);
    let defs = velopwl_mcp::mcp::tool_definitions();
    assert_eq!(defs.len(), 28);
    assert!(defs.iter().any(|d| d["name"] == "analyze_stability"));
    assert!(defs.iter().any(|d| d["name"] == "run_monte_carlo"));
    assert!(defs.iter().any(|d| d["name"] == "design_compensator"));
    assert!(defs.iter().any(|d| d["name"] == "optimize_design"));
    assert!(defs.iter().any(|d| d["name"] == "run_step_response"));
    assert!(defs.iter().any(|d| d["name"] == "synthesize_converter"));
    assert!(defs.iter().any(|d| d["name"] == "generate_design_report"));
    assert!(defs.iter().any(|d| d["name"] == "export_netlist"));
    assert!(defs.iter().any(|d| d["name"] == "transform_element"));
    assert!(defs.iter().any(|d| d["name"] == "manage_subcircuit"));
    assert!(defs.iter().any(|d| d["name"] == "add_element"));
    assert!(defs.iter().any(|d| d["name"] == "add_port"));
}
