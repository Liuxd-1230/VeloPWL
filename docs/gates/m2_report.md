# M2 gate report

- status: **PASS**
- generated_by: cargo xtask gate m2
- epoch_secs: 1798550774

## G1/G2 POP (compare with M1 long transient)

| item | POP CCM | M1 CCM | err% |
|---|---:|---:|---:|
| vout_avg (V) | 4.793839159 | 4.793842898 | 0.00008 |
| il_peak (A) | 1.117425670 | 1.117409259 | 0.00147 |
| il_valley (A) | 0.800113196 | 0.800095481 | 0.00221 |
| vout_ripple_pp (V) | 0.000901322 | 0.000901705 | 0.04246 |
| iterations | 1 | | |
| residual_norm | 1.078e-8 | | |

| item | POP DCM | M1 DCM | err% |
|---|---:|---:|---:|
| vout_avg (V) | 5.786801264 | 5.787094278 | 0.00506 |
| il_peak (A) | 0.275117745 | 0.275104736 | 0.00473 |
| vout_ripple_pp (V) | 0.000881942 | 0.000882772 | 0.09403 |
| iterations | 3 | | |
| residual_norm | 1.433e-8 | | |

## POP speed

- CCM: M1 long transient 57.7 ms -> POP 0.38 ms, speedup 153.1x
- DCM: M1 long transient 199.1 ms -> POP 1.00 ms, speedup 198.6x

## G3 CCM Gvd(s) 10 Hz-50 kHz (223 pts)

| item | got | target |
|---|---:|---:|
| dc_gain_db @10Hz | 21.723 | 21.72 (+-0.2) |
| f0 resonant peak Hz | 1584.9 | 1565 (+-2%) |
| fc Hz | 5697.3 | 5000-6000 |
| phase_margin_deg | -1.497 | extracted |
| gain_margin_db | Some(-3.7554137397714378) | extracted if exists |
| max_mag_db | 37.38 | |

## G4 DCM Gvd(s) features

- dc_gain_db 19.434 vs 19.676 (+-0.5)
- max_mag_db 19.434; max-dc 0.000 (<=1.0)
- min phase -135.1 deg; no -180 collapse
- fc Some(399.5347357370709), PM Some(95.59772287548677)

All: gate m0 PASS, gate m1 PASS, gate m2 PASS.
