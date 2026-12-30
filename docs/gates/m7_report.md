# M7 gate report

- status: **PASS**
- generated_by: `cargo xtask gate m7`
- epoch_secs: 1798598129

## G1 Isolated Flyback 48V->12V CCM (native Transformer)
- Vout=11.4232 V, mode=CCM, eff=95.06%, RHPZ detected=true

## G2 Peak Current-Mode Control (PCMC) 12V->7.5V (D=0.625)
- Mslope=0.6: Vout=7.5000 V, floquet_stable=true, subharmonic_risk=false
- Mslope=0.05: subharmonic bifurcation / negative-real Floquet multiplier detected=true

## G3 Web & MCP Live Canvas
- 17 MCP live tools + 7 digital logic gates + Transformer + A/B cursors + CSV/JSON export
- web build OK
