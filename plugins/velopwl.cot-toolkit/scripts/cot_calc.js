window.VeloPWLCommand = async function (inputs) {
  const vin = Number(inputs.vin) || 12;
  const vout = Number(inputs.vout) || 1.2;
  const fswHz = (Number(inputs.fsw_khz) || 500) * 1e3;
  const coutF = (Number(inputs.cout_uf) || 47) * 1e-6;

  const duty = Math.min(0.95, Math.max(0.02, vout / vin));
  const tonS = duty / fswHz;
  const tonNs = tonS * 1e9;
  const esrMinOhm = tonS / (2 * coutF);
  const ctonPf = (tonS * 1e-3 / 1.0) * 1e12; // Ichg=1mA, Vth=1V

  return {
    markdown: [
      `### COT 恒定导通时间参数计算结果`,
      ``,
      `$$T_{\\text{on}} = \\frac{V_{\\text{out}}}{V_{\\text{in}} \\cdot f_{\\text{sw}}} = \\mathbf{${tonNs.toFixed(1)}\\ \\text{ns}}$$`,
      ``,
      `- 稳态占空比：$D = ${(duty * 100).toFixed(2)}\\%$`,
      `- 物理 RC 单稳态参数（取 $I_{\\text{chg}} = 1\\ \\text{mA},\\ V_{\\text{th}} = 1\\ \\text{V}$）：$C_{\\text{ton}} = \\mathbf{${ctonPf.toFixed(1)}\\ \\text{pF}}$`,
      `- 满足 COT 无次谐波振荡的最小输出电容 ESR 判据：`,
      ``,
      `$$R_{\\text{ESR,min}} > \\frac{T_{\\text{on}}}{2 C_{\\text{out}}} = \\mathbf{${(esrMinOhm * 1e3).toFixed(2)}\\ \\text{m}\\Omega}$$`,
      ``,
      `> 工程建议：实际选取 $R_{\\text{ESR}} \\ge ${(esrMinOhm * 2e3).toFixed(2)}\\ \\text{m}\\Omega$，或在陶瓷电容方案中增加外部纹波注入网络（$R_r C_r$）。`
    ].join("\n")
  };
};
