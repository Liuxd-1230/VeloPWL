# VeloPWL M2 — POP 周期稳态 + 开关电路直接 AC 扫频

状态：已实现（cargo xtask gate m2 PASS）。M1 的 transient 引擎原样复用。

## 1. POP 状态向量与 Poincaré 映射

状态向量 x ∈ R^{n_s} 是电路的独立动态状态：所有电容电压 vC + 所有电感电流 iL，
按 net.devices 的确定顺序扫描（Capacitor → vC = v(a)−v(b)；Inductor → iL = 分支电流）。
本示例的 layout 为 ["iL:L1", "vC:C1"]，即 x = [iL, vC]。

- vec_from_state(net, &State) → Vec<f64>：抽 x。
- state_from_vec(net, x_vec, t0) → State：回写节点电压（接地电容直接赋值，浮空电容按 x[a]=x[b]+vC
  逐段传播）与电感支路电流；switch_on 由 clock.is_on_after(t0) 给出；二极管 mode 交给入口的 LCP。
- P(x) = vec_from_state(run_transient_from(net, state_from_vec(net,x,t0), t0 + T, false))，
  t0 = net.options.t_start，T = switching_period() = 1/fsw。单周期精确 Poincaré 映射。

## 2. Shooting + 阻尼 Newton

- 残差 F(x) = P(x) − x；收敛 ||F||∞ ≤ tol（默认 1e−7）且 ||F||∞/max(1,||x||∞) ≤ rel_tol (1e−6)。
- 单周期状态转移矩阵（Monodromy）用中心差分：
    eps_j = max(1e−6·|x_j|, 1e−6)
    Φ[:,j] = (P(x+eps_j e_j) − P(x−eps_j e_j))/(2 eps_j)
  J = Φ − I，解 J Δx = −F(x)。（用 mna.rs 的稠密高斯消元。）
- Armijo 阻尼回溯 α∈{1,0.5,0.25,0.125}，要求 ||F(x+αΔx)||∞ 严格下降；
  J 奇异/线搜索失败时先自由跑 2–5 个开关周期预热再续 Newton。
- 冷启动：x=0；默认先 4 个自由周期预热（不计 iterations）。迭代计数只计 Newton 外循环。
- 收敛后从 x* 以 record_samples=true 重跑一个完整周期，直接用 metrics::compute 得 Metrics。
  PopResult: converged, iterations, residual_norm, steady_state_vec, steady_state,
  monodromy_phi, one_cycle_samples, metrics, diagnostics, warmup_cycles, elapsed_ms。

## 3. 直接 AC：Floquet / 采样数据小信号

在 x* 处线性化一个周期：δx_{k+1} = Φ δx_k + Γ_d δd。

- Γ_d = [P(x*, D+δD) − P(x*, D−δD)] / (2 δD)，δD=1e−5（对 PwlSwitch.clock.duty 中心差分）。
- 对每个 ω=2πf：
    (e^{jωT} I − Φ) X̂ = Γ_d
    取输出电容（vout 所在 cap 的 state slot）分量 C_out X̂ = Gvd(jω)
    mag_db = 20 log10|G|；phase_deg 连续 unwrap，并在低频归零到 0°。
- fc：mag_db 由正穿负的 0 dB 点（log f 线性插值），PM = 180° + ∠G(jωc)。
- f180：相位下穿 −180° 的点；gain_margin_db = −mag_db(f180)（无则 None）。
- AcResult: converged, points[freq_hz, mag_db, phase_deg, re, im], dc_gain_db, fc_hz,
  phase_margin_deg, gain_margin_db, resonant_peak_hz, max_mag_db, diagnostics。

## 4. CCM / DCM 解析 AC 基准

- CCM：Gvd(0) ≈ 21.72 dB（12.19 V）；LC 谐振 f0 = 1/(2π√(LC)) = 1.565 kHz（附近相位穿过 −90°）；
  增益穿越 fc∈[5.0, 6.0] kHz。实测 f0=1584.9 Hz（+1.27%）、dc=21.723 dB。
- DCM：无 LC 双极点尖峰，max_mag_db − dc_gain_db ≤ 1.0 dB（一阶滚降）；
  低频 ∂Vout/∂D 数值基准 = 9.6343 V → 19.676 dB；实测 19.434 dB（差 0.24 dB）。
- G1/G2 POP 精度：CCM 对 M1 15ms 结果 ≤0.05%，DCM 对 M1 40ms 结果 ≤0.1%。
- 加速比：POP 只跑一个周期（4 预热 + Newton 几个周期）vs M1 15ms/40ms 长瞬态，report 中有实测。

## 5. 入口与门禁

- crates/velopwl-core/src/pop.rs：state_layout/state_dim/state_labels, vec_from_state,
  state_from_vec, poincare_map, solve_pop, PopOptions, PopResult。
- crates/velopwl-core/src/ac.rs：sweep_control_to_output(net,&pop,&AcOptions{10,50k,60,1e-5}) → AcResult。
- 测试：crates/velopwl-core/tests/m2_pop.rs, m2_ac_bode.rs。
- cargo xtask gate m2：验证 G1–G4 并写 docs/gates/m2_report.md。
