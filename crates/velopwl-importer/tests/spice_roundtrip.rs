use velopwl_core::design::{synthesize_converter, DesignSpec};
use velopwl_core::netlist::Netlist;
use velopwl_core::pop::solve_pop;
use velopwl_core::transient::run_transient;
use velopwl_importer::{export_spice_netlist, import_spice};
use velopwl_ir::{CircuitIR, Element, NumExpr, SwitchControl, Waveform};

fn load_ir(raw: &str) -> CircuitIR {
    serde_json::from_str(raw).expect("circuit json")
}

fn num(e: &NumExpr) -> f64 {
    match e {
        NumExpr::Number(v) => *v,
        other => panic!("expected resolved number, got {other:?}"),
    }
}

fn simulate(ir: &CircuitIR) -> (f64, Option<f64>, f64) {
    let diags = velopwl_ir::validate(ir);
    assert!(diags.is_empty(), "imported IR failed validate: {:?}", diags);
    let net = Netlist::from_ir(ir).expect("netlist");
    let pop = solve_pop(&net);
    let tran = run_transient(&net);
    assert!(
        pop.converged || tran.converged,
        "neither POP nor Transient converged; pop={:?} tran_diags={:?}",
        pop.diagnostics,
        tran.diagnostics
    );
    let vout = if pop.converged {
        pop.metrics.vout_avg
    } else {
        tran.metrics.vout_avg
    };
    let fsw = pop.period.filter(|p| *p > 0.0).map(|p| 1.0 / p);
    let tran_vout = tran.metrics.vout_avg;
    (vout, fsw, tran_vout)
}

fn assert_roundtrip(ir: &CircuitIR, vout_tol: f64, fsw_rel: f64) {
    let exported = export_spice_netlist(ir);
    let re = import_spice(&exported.content);
    assert!(
        re.ok,
        "re-import failed for {}: {:?}\n--- netlist ---\n{}",
        ir.meta.name, re.diagnostics, exported.content
    );
    let cir = re.circuit.expect("circuit");
    assert!(
        !cir.parameters.is_empty() || ir.parameters.is_empty(),
        "parameters must stay populated"
    );
    for (k, v) in &ir.parameters {
        let got = cir
            .parameters
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(k))
            .map(|(_, x)| *x);
        assert_eq!(got, Some(*v), "parameter {k} missing after re-import");
    }
    for el in &cir.elements {
        match el {
            Element::Resistor { r, .. } => assert!(num(r).is_finite()),
            Element::Capacitor { c, .. } => assert!(num(c).is_finite()),
            Element::Inductor { l, .. } => assert!(num(l).is_finite()),
            Element::Vsource {
                waveform: Waveform::Dc { value },
                ..
            } => assert!(num(value).is_finite()),
            _ => {}
        }
    }

    let (v0, f0, t0) = simulate(ir);
    let (v1, f1, t1) = simulate(&cir);
    assert!(
        (v1 - v0).abs() <= vout_tol,
        "{} Vout mismatch: original={v0:.5} reimport={v1:.5} (tran {t0:.5} vs {t1:.5})",
        ir.meta.name
    );
    if let (Some(a), Some(b)) = (f0, f1) {
        let rel = (a - b).abs() / a.max(1.0);
        assert!(
            rel <= fsw_rel,
            "{} fsw mismatch: original={a:.1} Hz reimport={b:.1} Hz",
            ir.meta.name
        );
    }
}

#[test]
fn open_loop_buck_spice_roundtrip_simulates() {
    let ir = load_ir(include_str!("../../../examples/m1_buck_12v5v_ccm.circuit.json"));
    let exported = export_spice_netlist(&ir);
    assert!(exported.content.contains("{Vin}") || exported.content.contains("DC 12"));
    assert!(exported.content.contains(".param"));
    let re = import_spice(&exported.content);
    assert!(re.ok, "{:?}", re.diagnostics);
    let cir = re.circuit.unwrap();
    assert!(cir
        .elements
        .iter()
        .any(|e| matches!(e, Element::PwlSwitch { .. })));
    assert!(cir.elements.iter().any(|e| matches!(
        e,
        Element::Diode {
            ron: NumExpr::Number(r),
            ..
        } if (*r - 0.02).abs() < 1e-12
    )));
    assert_roundtrip(&ir, 0.08, 0.05);
}

#[test]
fn wizard_type3_buck_spice_roundtrip_simulates() {
    let spec = DesignSpec {
        topology: "buck".into(),
        vin: 12.0,
        vout: 5.0,
        iout: 2.0,
        fsw_hz: 200_000.0,
        max_ripple_pct: 1.0,
        target_pm_deg: 55.0,
        target_fc_hz: None,
        load_step_pct: 50.0,
        r1_ohm: 10_000.0,
        run_monte_carlo: false,
        mc_samples: 4,
        name: Some("wiz-buck-12v-to-5v".into()),
    };
    let report = synthesize_converter(&spec).expect("wizard buck");
    let ir = report.circuit;
    let exported = export_spice_netlist(&ir);
    assert!(
        exported.content.contains("@velopwl compensator"),
        "compensator directive missing:\n{}",
        exported.content
    );
    assert!(exported.content.contains("PULSE("));
    assert!(exported.content.contains("Laplace="));
    assert!(exported.content.contains(".model D_D1"));
    let re = import_spice(&exported.content);
    assert!(re.ok, "{:?}\n{}", re.diagnostics, exported.content);
    let cir = re.circuit.unwrap();
    assert!(
        cir.elements
            .iter()
            .any(|e| matches!(e, Element::Compensator { .. })),
        "compensator lost: {:?}",
        cir.elements.iter().map(|e| e.id()).collect::<Vec<_>>()
    );
    assert!(cir.elements.iter().any(|e| matches!(
        e,
        Element::PwlSwitch {
            control: SwitchControl::Signal { .. },
            ..
        }
    )));
    assert!(cir.elements.iter().any(|e| matches!(
        e,
        Element::Sawtooth { .. }
            | Element::Vsource {
                waveform: Waveform::Pulse { .. },
                ..
            }
    )));
    assert!(cir.elements.iter().any(|e| matches!(
        e,
        Element::Diode {
            vf: NumExpr::Number(vf),
            ron: NumExpr::Number(ron),
            ..
        } if (*vf - 0.35).abs() < 1e-9 && (*ron - 0.03).abs() < 1e-9
    )));
    assert_roundtrip(&ir, 0.12, 0.08);
}

#[test]
fn cot_buck_spice_roundtrip_restores_srlatch_and_simulates() {
    let ir = load_ir(include_str!(
        "../../../plugins/velopwl.cot-toolkit/templates/cot_buck_12v1v2.circuit.json"
    ));
    let exported = export_spice_netlist(&ir);
    assert!(
        exported.content.contains("@velopwl srlatch"),
        "SrLatch must be written as a structured comment, got:\n{}",
        exported.content
    );
    assert!(exported.content.contains("SR_COT") || exported.content.contains("id=SR_COT"));
    assert!(exported
        .warnings
        .iter()
        .any(|w| w.contains("SrLatch") || w.contains("srlatch")));
    let re = import_spice(&exported.content);
    assert!(re.ok, "{:?}\n{}", re.diagnostics, exported.content);
    let cir = re.circuit.unwrap();
    assert!(
        cir.elements
            .iter()
            .any(|e| matches!(e, Element::SrLatch { id, .. } if id == "SR_COT")),
        "SrLatch SR_COT was not restored"
    );
    assert!(cir.elements.iter().any(|e| matches!(
        e,
        Element::PwlSwitch { id, control: SwitchControl::Signal { signal, .. }, .. }
            if id == "S_TON_RST" && signal == "gate_n"
    )));
    assert!(cir
        .elements
        .iter()
        .any(|e| matches!(e, Element::Comparator { .. })));
    assert_roundtrip(&ir, 0.08, 0.12);
}

#[test]
fn generic_param_pulse_switch_behavioral_and_laplace_import() {
    let txt = "\
.param Vin=12 L=47u C=220u Rload=5 Vref=5 fsw=200k
V1 vin 0 DC {Vin}
VREF vref 0 DC {Vref}
S1 vin sw gate 0 SW_S1
.model SW_S1 SW(Ron=0.04 Roff=1e7 Vt=0.5 Vh=0)
D1 0 sw D_D1
.model D_D1 D(Vfwd=0.35 Ron=0.03 Roff=10000000)
L1 sw vout {L} ic=0 Rser=0.01
C1 vout 0 {C} ic=0 Rser=0.01
R1 vout 0 {Rload}
V_RAMP ramp 0 PULSE(0 1 0 4.975u 1n 1n 5u)
E_COMP1_raw COMP1_raw 0 VALUE={V(vref)-V(vout)} Laplace=1884.9555921538758/s*(1+s/8482.300164692441)/(1+s/439822.971502571)*(1+s/11309.733552923255)/(1+s/565486.677646163)
B_COMP1 dctrl 0 V=limit(V(COMP1_raw),0.05,0.92)
B_CMP1 gate 0 V=if(V(dctrl)>V(ramp),1,0)
.tran 1e-7 80e-6
.end
";
    let re = import_spice(txt);
    assert!(re.ok, "{:?}", re.diagnostics);
    let cir = re.circuit.unwrap();
    assert!((cir.parameters["Vin"] - 12.0).abs() < 1e-12);
    let v1 = cir
        .elements
        .iter()
        .find(|e| matches!(e, Element::Vsource { id, .. } if id == "V1"))
        .unwrap();
    match v1 {
        Element::Vsource {
            waveform: Waveform::Dc { value },
            ..
        } => assert!((num(value) - 12.0).abs() < 1e-12),
        other => panic!("{other:?}"),
    }
    assert!(cir.elements.iter().any(|e| matches!(
        e,
        Element::PwlSwitch {
            control: SwitchControl::Signal { signal, .. },
            on,
            ..
        } if signal == "gate" && (num(&on.r) - 0.04).abs() < 1e-12
    )));
    assert!(cir.elements.iter().any(|e| matches!(
        e,
        Element::Vsource {
            id,
            waveform: Waveform::Pulse { .. },
            ..
        } if id == "V_RAMP"
    )));
    assert!(cir
        .elements
        .iter()
        .any(|e| matches!(e, Element::Compensator { .. })));
    assert!(cir
        .elements
        .iter()
        .any(|e| matches!(e, Element::Comparator { .. })));
    assert!(
        velopwl_ir::validate(&cir).is_empty(),
        "{:?}",
        velopwl_ir::validate(&cir)
    );
}

#[test]
fn undefined_param_and_nan_are_imp_e002() {
    let missing = import_spice(".param Vin=12\nR1 a 0 {MissingParam}\n.end\n");
    assert!(!missing.ok);
    assert!(missing
        .diagnostics
        .iter()
        .any(|d| d.code == "IMP-E002" && d.message.contains("MissingParam")));

    let nan_param = import_spice(".param Vin=NaN\nR1 a 0 {Vin}\n.end\n");
    assert!(!nan_param.ok);
    assert!(nan_param.diagnostics.iter().any(|d| d.code == "IMP-E002"));

    let nan_elem = import_spice("R1 a 0 NaN\n.end\n");
    assert!(!nan_elem.ok);
    assert!(nan_elem.diagnostics.iter().any(|d| d.code == "IMP-E002"));
}

#[test]
fn arithmetic_param_expression_resolves() {
    let r = import_spice(".param Vin=12 Gain=2\nR1 a 0 {Vin*Gain}\nV1 a 0 DC {Vin/2}\n.end\n");
    assert!(r.ok, "{:?}", r.diagnostics);
    match &r.elements[0] {
        Element::Resistor {
            r: NumExpr::Number(v),
            ..
        } => assert!((*v - 24.0).abs() < 1e-12),
        other => panic!("{other:?}"),
    }
}
