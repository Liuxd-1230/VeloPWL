window.VeloPWLCommand = async function (inputs, api) {
  const ctx = await api.getContext();
  const lStray = (Number(inputs.l_stray_nh) || 15) * 1e-9;
  const cOss = (Number(inputs.c_oss_pf) || 220) * 1e-12;
  const vin = Number(inputs.vin) || 12;
  const fsw = (Number(inputs.fsw_khz) || 200) * 1e3;
  const rth = Number(inputs.rth_ja) || 45;

  const fRingMhz = 1 / (2 * Math.PI * Math.sqrt(lStray * cOss)) / 1e6;
  const rSnub = Math.sqrt(lStray / cOss);
  const cSnubPf = 3 * cOss * 1e12;
  const pSnubMw = (3 * cOss) * vin * vin * fsw * 1e3;

  const lb = ctx.metrics?.loss_breakdown;
  const swLoss = lb ? (lb.switch_cond_w + lb.switch_sw_w) : 0;
  const dioLoss = lb ? lb.diode_cond_w : 0;
  const dtSw = swLoss * rth;
  const dtDio = dioLoss * rth;

  return {
    markdown: [
      `### RC 吸收网络设计与热估算报告`,
      ``,
      `#### 1. 开关节点振铃抑制（RC Snubber）`,
      `- 预估振铃频率：$f_{\\text{ring}} = \\frac{1}{2\\pi\\sqrt{L_{\\text{stray}} C_{\\text{oss}}}} = \\mathbf{${fRingMhz.toFixed(1)}\\ \\text{MHz}}$`,
      `- 推荐吸收电阻：$R_{\\text{snub}} \\approx \\sqrt{\\frac{L_{\\text{stray}}}{C_{\\text{oss}}}} = \\mathbf{${rSnub.toFixed(1)}\\ \\Omega}$`,
      `- 推荐吸收电容：$C_{\\text{snub}} \\approx 3 C_{\\text{oss}} = \\mathbf{${cSnubPf.toFixed(0)}\\ \\text{pF}}$`,
      `- 吸收电阻功耗：$P_{\\text{snub}} = C_{\\text{snub}} V_{\\text{in}}^2 f_{\\text{sw}} = \\mathbf{${pSnubMw.toFixed(1)}\\ \\text{mW}}$`,
      ``,
      `#### 2. 当前电路实时损耗与结温温升（$T_a = 25^\\circ\\text{C},\\ R_{\\theta JA} = ${rth}\\ ^\\circ\\text{C/W}$）`,
      lb
        ? `- 开关管总损耗：**${(swLoss * 1e3).toFixed(1)} mW** → 温升 $\\Delta T_j = ${dtSw.toFixed(1)}^\\circ\\text{C}$（结温约 **${(25 + dtSw).toFixed(1)} °C**）\n- 二极管导通损耗：**${(dioLoss * 1e3).toFixed(1)} mW** → 温升 $\\Delta T_j = ${dtDio.toFixed(1)}^\\circ\\text{C}$（结温约 **${(25 + dtDio).toFixed(1)} °C**）`
        : `- 当前尚未运行 POP 仿真，运行后将自动读取实时损耗拆解。`
    ].join("\n")
  };
};
