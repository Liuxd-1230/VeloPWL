# M3A gate report

- status: **PASS**
- generated_by: cargo xtask gate m3a
- epoch_secs: 1798614762

## G1 MCP stdio
- initialize protocolVersion=2024-11-05, capabilities.tools={}, serverInfo.name=velopwl-mcp
- tools/list: validate_circuit, run_transient, run_pop, run_ac_bode, sweep_params, import_model, analyze_stability, run_monte_carlo, design_compensator, run_fft_spectrum, measure_waveform, optimize_design, run_step_response, get_schematic, new_schematic, set_schematic, add_element, update_element, remove_element, connect_pins, add_port, set_parameter, run_simulation, transform_element, manage_subcircuit, synthesize_converter, generate_design_report, export_netlist

## G2 tools/call (CCM example)
- validate_circuit: valid=true; invalid circuit: valid=false with IR-E diagnostics
- run_pop: converged=true, mode=CCM, vout_avg=4.793839 (err 0.00002%)
- run_ac_bode: converged=true, dc_gain_db=21.723, fc_hz=5697.3
- run_transient: converged=true, mode=CCM, no waveform by default
- sweep_params Rload [5,10,20,50]: modes=["CCM", "CCM", "CCM", "DCM"]; vout_avg=["4.793839", "4.809369", "4.817171", "5.786801"]; elapsed_ms=1.5024000000000002

## G3 CLI smoke
- validate / pop / ac / sweep: all exit 0, stdout JSON parsed

## G4 robustness
- invalid JSON -> -32700; unknown method -> -32601; unknown tool -> error; missing field -> isError true; ping after errors works

## G5 regression
- gate m0 PASS, gate m1 PASS, gate m2 PASS, gate m3a PASS
