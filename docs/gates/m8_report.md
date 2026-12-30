# M8 gate report

- status: **PASS**
- generated_by: `cargo xtask gate m8`
- epoch_secs: 1798633515

## G1 Synchronous Buck 12V->3.3V with Deadtime
- Vout=3.2646 V, mode=CCM, eff=95.69%, body_diode_deadtime_loss=0.151 W, shoot_through_overlap=false

## G2 Parallel Monte Carlo Tolerance & Yield
- 50 samples (L±15%, C±20%, Rload±10%) + Floquet stability: yield=100.0%, Vout=4.7938±0.0017 V, elapsed=37.6 ms

## G3 Web Workbench & MCP
- 18 MCP tools (+run_monte_carlo), Radix-2 FFT spectrum + THD + f1/2 subharmonic spur, schematic vector SVG export, local project library
- web build OK
