# M1 验收的解析预期（v0.2 — 含 Vf / Ron 的损耗口径）

> v0.1 的“理想无损公式”对本网表的默认参数不适用：默认 S1.Ron=0.05Ω、D1.Vf=0.3V、D1.Ron=0.02Ω。
> 例：CCM 无损耗公式给 5.000V，而含损稳态约 4.794V（误差 >4%，会把 1% 门直接打挂）。本文件已全部按含损伏秒/电荷平衡重算。

## 统一基线

Vin = 12V, D = 5/12, fsw = 200kHz (Ts = 5µs), L = 47µH, C = 220µF, 无 ESR；
S1: Ron,S = 0.05Ω；D1: Vf = 0.3V, Ron,D = 0.02Ω, Roff = 1e8Ω。
CCM: Rload = 5Ω, **tEnd = 15ms**；DCM: Rload = 50Ω, **tEnd = 40ms**。
**metricsWindowCycles = 4**：所有均值/纹波/峰谷只统计 tEnd 前最后 4 个完整开关周期。

## G1 — CCM（Rload = 5Ω）

含 loss 的平均伏秒（i≈Iout，误差 <0.01%）：

    R_eq = D·Ron,S + (1−D)·Ron,D = 0.0325 Ω
    Vout = [D·Vin − (1−D)·Vf] / [1 + R_eq/Rload] = 4.79384 V
    Iout = Vout/Rload = 0.95877 A
    ΔIL = (Vin − Vout − Iout·Ron,S)·D·Ts/L = 0.31730 A
    IL_peak = Iout + ΔIL/2 = 1.11742 A
    IL_valley = Iout − ΔIL/2 = 0.80012 A
    vout_ripple_pp ≈ ΔIL/(8·fsw·C) = 0.9014 mV

（完整周期 ODE 数值校核：Vout_avg = 4.79425V，ΔIL_pp = 0.31732A，vpp=0.90149mV；与闭式在 0.01% 以内，同一 1% 门。）

## G2 — DCM（Rload = 50Ω）

含 loss 的精确分段指数方程（未知量 v, Ipk, D2）：

    Ipk = (Vin − v)/Ron,S · (1 − exp(−Ron,S·D·Ts/L))
    D2·Ts = (L/Ron,D) · ln(1 + Ipk·Ron,D/(v + Vf))
    电荷平衡: v/Rload = (1/T)·(∫on i dt + ∫off i dt)

单变量求根 → v = 5.78683V，Ipk = 0.27510A，D2 = 0.42465，Iout = 0.11574A，vpp ≈ 0.883mV。
（线性化闭环近似 5.78661V 与精确指数解差 0.004%，同用于 1% 门。）

## 近理想 sanity（仅对照，不作门）

若把 Vf=0 且 Ron,S=Ron,D=0：
- CCM: Vout = D·Vin = 5.000V，ΔIL = 0.31028A，IL_peak=1.15514A，IL_valley=0.84486A，vpp≈0.88149mV。
- DCM: K=2L/(R·Ts)=0.376，M=2/(1+√(1+4K/D²))=0.48679 → 5.84149V，Iout=0.11683A，Ipk=0.27298A，D2=0.43928。
**默认带损网表不使用这组值。**
