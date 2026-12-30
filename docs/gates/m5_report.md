# M5 gate report

- status: **PASS**
- generated_by: `cargo xtask gate m5`
- epoch_secs: 1798596766

- G1 Boost 12V->24V CCM: vout_avg=23.4853 V (POP vs tran err 0.0002%), efficiency=97.86% (Pin=28.18 W, Pout=27.58 W, SW=0.110 W, Diode=0.494 W, balance err 0.01%), RHPZ min_phase=-307.3 deg
- G2 Closed-loop T(s): gain@10Hz=16.38 dB, fc=67.0 Hz, PM=99.7 deg, GM=None
- G3 Load-step pulse + generic probes: vout_dip=4.6461 V, recovered=4.9978 V, probes=["v(vout)", "i(L1)", "i(ILOAD)", "s(dctrl)", "s(err)"]
- G4 Vcvs/Vccs/Pwl/Pulse/Sin + non-vout node + web build PASS
