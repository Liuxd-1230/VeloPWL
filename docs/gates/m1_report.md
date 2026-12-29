# M1 gate report

- status: **PASS**
- generated_by: cargo xtask gate m1
- epoch_secs: 1798552268
- command: cargo test --release --workspace --all-targets --quiet
- cargo_test: test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.06s | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.19s | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.24s | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.20s | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.25s | test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.19s | test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.50s | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.05s | test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 14 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.02s | test result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s | test result: ok. 0 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.00s

## M1 acceptance metrics (loss-included baseline)

| item | got | want | err |
|---|---:|---:|---:|
| G1 CCM vout_avg (V) | 4.793843 | 4.79384 | 0.0001% |
| G1 CCM vout_ripple_pp (V) | 0.0009017 | 0.0009014 | 0.0338% |
| G1 CCM il_peak (A) | 1.117409 | 1.11742 | 0.0010% |
| G1 CCM il_valley (A) | 0.800095 | 0.80012 | 0.0031% |
| G2 DCM vout_avg (V) | 5.787094 | 5.78683 | 0.0046% |
| G2 DCM il_peak (A) | 0.275105 | 0.27510 | 0.0017% |
| G2 DCM vout_ripple_pp (V) | 0.0008828 | 0.000883 | 0.0258% |
| G3 DCM zero-cross err (s) | 1.899e-10 | <=1e-9 | |
| G4 CCM diode_toggles | 6000 | 6000 (2/cycle) | |
| G4 DCM diode_toggles | 16000 | 16000 (2/cycle) | |
| G4 max_mode_pivots | 2 | <=8 | |
| G5 CCM Pin/Pout (W) | 4.7941/4.5962 | | loss 0.1979 |

## stats
- CCM: SolveStats { steps: 162297, be_steps: 6135, tr_steps: 156162, events: 6135, lcp_calls: 6136, total_mode_pivots: 12272, max_mode_pivots: 2, rejected_steps: 0, diode_toggles: 6000 }
- DCM: SolveStats { steps: 448501, be_steps: 23937, tr_steps: 424564, events: 23937, lcp_calls: 23938, total_mode_pivots: 47876, max_mode_pivots: 2, rejected_steps: 0, diode_toggles: 16000 }
