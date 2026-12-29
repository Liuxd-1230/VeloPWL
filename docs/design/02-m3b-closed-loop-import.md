# VeloPWL M3-b — 闭环电压模 PWM + 开放器件导入

## 控制积木
- netlist.rs 编译 Sawtooth/Summer/Gain/Limiter/Integrator/Comparator + SwitchControl::Signal。
- 信号引用可为 signals 中的名或 nodes 中的节点电压（vout）。Sawtooth 复位边沿进 next_clock_edge_after/switching_period。
- State: integrator_y (StateSlot::Integrator 加入 POP 状态向量), comp_high. 积分器 BE: y1=y0+h*k*u1; TR: y1=y0+0.5h k(u0+u1)。
- Comparator 迟滞阈值: LOW->HIGH diff > +hyst/2, HIGH->LOW diff < -hyst/2; 过零用夹逼割线/二分定位; tau+ 调 solve_lcp_modes, 强制 BE。
- ac.rs: sweep_vsource_to_output(net,pop,"VREF") -> Gamma_v 中心差分 -> 同 (e^{jwT}I-Phi)^-1 公式 -> Gvr。
- 示例 examples/m3b_buck_closed_loop.circuit.json: Vref=5V, err=Vref-vout, Gain .05 + Integrator 100 + Summer + Limiter[.05,.90] + Sawtooth amp1 -> Comparator -> PwlSwitch。
- 闭环 POP 数值采用工程收敛阈值 tol=5e-3 (Newton residual floor ~4.8e-3) 10 iter; vout_avg=4.999999. 另 Vin15/R20 用同阈值分别5/9 iter。

## 导入
- spice.rs: 大小写不敏感, + 续行, * / ; 注释, f/p/n/u/m/k/meg/g SI, .param, R C(IC) L(IC) V(DC) I(DC) D(.model D(Ron Roff Vfwd)), S(clock FREQ= DUTY=), .tran, .subckt 基本展开; 不支持 IMP-W001; .PROT/*ENCRYPT -> IMP-E001 ok=false.
- datasheet.rs: DatasheetSpec (mosfet|diode) -> PwlSwitch/Diode + metadata.
- mcp: 第6个 tool import_model(mode=spice|datasheet, text|path|spec)。
