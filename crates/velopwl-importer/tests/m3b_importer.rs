use velopwl_importer::{fit_datasheet, import_spice, DatasheetSpec};
#[test]
fn m3b_spice_import_and_encryption_block() {
    let txt="* sample\n.param Vin=12 D=0.4166666667 fsw=200k L=47u C=220u Rload=5\nV1 vin 0 DC $Vin\nS1 vin sw CLK 0 SW1 FREQ=$fsw DUTY=$D\n.model SW1 SW(Ron=0.05 Roff=1e7 Vt=0.5)\nD1 0 sw DMOD\n.model DMOD D(Ron=0.02 Roff=1e8 Vfwd=0.3)\nL1 sw vout 47u\nC1 vout 0 220u\nR1 vout 0 5\n.tran 1e-7 40e-6\n.end\n";
    let r = import_spice(txt);
    assert!(r.ok);
    assert_eq!(r.elements.len(), 6);
    let cir = r.circuit.unwrap();
    assert!(velopwl_ir::validate(&cir).is_empty());
    let net = velopwl_core::netlist::Netlist::from_ir(&cir).unwrap();
    let p = velopwl_core::pop::solve_pop(&net);
    assert!(p.converged);
    assert!((p.metrics.vout_avg - 4.79384).abs() / 4.79384 < 0.01);
    let e = import_spice("*ENCRYPT\n.PROT\nV1 a 0 DC 1\n.end\n");
    assert!(!e.ok);
    assert!(e.diagnostics.iter().any(|d| d.code == "IMP-E001"));
}
#[test]
fn m3b_datasheet_fitting() {
    let s:DatasheetSpec=serde_json::from_value(serde_json::json!({"kind":"mosfet","id":"M1","p":"vin","n":"sw","rds_on_ohm":0.05,"body_diode_vf":0.3,"body_diode_ron":0.02,"control":{"type":"clock","freq":200000.0,"duty":0.4166666667,"phaseDeg":0.0}})).unwrap();
    let f = fit_datasheet(&s);
    assert!(f.ok);
    assert_eq!(f.elements.len(), 2);
    let d:DatasheetSpec=serde_json::from_value(serde_json::json!({"kind":"diode","id":"D1","anode":"gnd","cathode":"sw","vf_v":0.3,"if_test_a":1.0,"ir_leak_ua":1.0,"vr_test_v":100.0})).unwrap();
    let g = fit_datasheet(&d);
    assert!(g.ok);
    assert_eq!(g.elements.len(), 1);
}
