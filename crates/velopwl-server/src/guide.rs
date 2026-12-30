//! VeloPWL Workbench Guide Knowledge Base & Interactive UI Co-Pilot helpers.
//!
//! Equips the Pi Agent Harness with structured, accurate self-knowledge of VeloPWL's
//! simulation engines, UI controls, workflows, power-electronics troubleshooting,
//! and interactive `guide_ui_action` capabilities so the Agent acts as a knowledgeable
//! human-AI companion whenever the user is unsure how to operate or interpret the system.

use serde_json::{json, Value};

pub fn lookup_guide(topic: &str) -> Value {
    let key = topic.trim().to_ascii_lowercase();
    let (resolved_topic, title, summary, sections) = match key.as_str() {
        "bode" | "bode_ac" | "ac" | "frequency" => (
            "bode_ac",
            "波特图（AC 小信号扫频）使用与排查指南",
            "VeloPWL 采用 Floquet / 采样数据线性化直接从开关电路 POP 稳态提取小信号频响；自激变频电路（如 ACOT/COT）自动启用「触发式 POP + 周期平均 Floquet」扫频。",
            json!([
                {
                    "heading": "1. 六种小信号传递函数模式",
                    "points": [
                        "AUTO：原理图含物理 Bode 探针 (bode_probe) 时优先扫 Middlebrook 环路增益 T(s)；否则闭环扫 Gvr、开环扫 Gvd。",
                        "Gvd：开环控制到输出（功率级 LC 双极点 + ESR 零点 + Boost/Flyback/Buck-Boost RHPZ）。",
                        "Gvr：闭环参考到输出 V(vout)/V(VREF)，低频应接近 0 dB、0°。",
                        "T(s) 环路增益：支持物理串联 AC 扰动源 (ac_source) + 双端 Bode 探针 (bode_probe: -V(num)/V(den))，直接读穿越频率 fc、相位裕度 PM（推荐 45°~65°）和增益裕度 GM（推荐 > 8 dB）。",
                        "Gvg 音频抑制比（PSRR）：输入电压源到输出节点 V(vout)/V(Vin)，评估输入纹波衰减能力。",
                        "Zout 输出阻抗：向输出注入交流小信号电流，直接绘制输出阻抗幅相曲线（单位 dBΩ），评估负载阶跃过冲与滤波电容 ESR/ESL 效果。"
                    ]
                },
                {
                    "heading": "2. 物理 AC 扰动源 (ac_source) 与双端 Bode 探针 (bode_probe)",
                    "points": [
                        "与 SIMPLIS AC_SOURCE + BODE_PROBE2 语义一致：ac_source 在直流/瞬态/POP 中为 0 V 短路（电压型）或 0 A 开路（电流型），零静态影响；在 AC 扫频时注入小信号激励。",
                        "bode_probe 为纯双端测量器件（num/den，零电气负载），串联在反馈环路低阻输出侧（vout）与高阻反馈输入侧（vfb）之间，直接按 Middlebrook 比率 T(s) = -V(num)/V(den) 扫频，且对极性完全免疫。",
                        "有效频带限制：开关变换器采样数据线性化在 f_sw/2（Nyquist 频率）以上会出现混叠镜像，VeloPWL 会自动提示 AC-NYQUIST-ALIAS 并仅在 f <= f_sw/2 内提取 fc/PM/GM。"
                    ]
                },
                {
                    "heading": "3. 为什么会扫不出波特图？",
                    "points": [
                        "电路未闭合或缺少开关激励（如功率管悬空、比较器未翻转）。",
                        "电路处于发散/严重次谐波振荡状态导致 POP 无法收敛：先切「示波器 → 瞬态」确认稳态波形，增大输出电容 ESR 或增加斜坡补偿后再扫频。",
                        "ACOT / COT 电路：请确保反馈比较器输入为 vref 与 vout，且输出电容 ESR 满足 R_ESR >= Ton/(2*C) 以保证稳定开关周期。"
                    ]
                }
            ]),
        ),
        "pop" | "transient" | "pop_transient" | "scope" | "waveform" => (
            "pop_transient",
            "示波器、POP 稳态与瞬态仿真指南",
            "POP 直接求解周期不动点（1 周期即得稳态与 Floquet 稳定性），瞬态展示从 tStart 到 tEnd 的真实时域演化。",
            json!([
                {
                    "heading": "1. POP 稳态 vs 瞬态切换",
                    "points": [
                        "POP 稳态：毫秒级直达稳态，默认平铺 5 个周期（可在右上角设置调整 1~20 周期）；固定时钟与自激 ACOT/COT 均支持。",
                        "瞬态：用于观察冷启动、负载阶跃、大信号扰动，或 POP 不稳定/发散时的真实振荡波形。"
                    ]
                },
                {
                    "heading": "2. 窗口「末 4 / 8 / 20 周期」原理",
                    "points": [
                        "对固定时钟电路按开关周期 T=1/fsw 截取最后 N 个周期；对无时钟自激电路（ACOT/COT）自动从瞬态开关事件测量真实开关频率并精确截取最后 N 个周期。",
                        "选择「全量」可看整个 tStart~tEnd 过程；点击波形后可用键盘 ←/→ 平移、+/- 缩放、0 复位。"
                    ]
                },
                {
                    "heading": "3. 探针、分图、标尺、FFT 与数学计算器",
                    "points": [
                        "点击顶部探针工具 (P) 后点画布节点/器件，可一键添加 v(node)/i(dev) 曲线。",
                        "点击曲线标签上的 P1/P2 可自由切换所在窗格，或点「分图 / 合图 / + Plot」。",
                        "点「标尺」测 Δt、频率与压差；点「FFT」看基频、THD 与半频次谐波；点「fx」输入如 v(sw)*i(S1) 计算瞬时功率。"
                    ]
                }
            ]),
        ),
        "acot" | "cot" | "acot_cot" | "hysteretic" => (
            "acot_cot",
            "ACOT / COT 恒定导通时间变换器设计要点",
            "COT/ACOT 属于变频自激控制，无固定锯齿波时钟，靠输出纹波触底触发固定/自适应导通脉冲。",
            json!([
                {
                    "heading": "1. 核心物理模块",
                    "points": [
                        "谷值反馈比较器 CMP_FB（inp=vref, inn=vout, hyst≈1~5 mV）触发 SR_COT 置位。",
                        "自适应导通时间定时器：由 VIN 经 R_TON 向 C_TON 充电（低侧导通时由 S_RST 复位），CMP_TON 比较 v_ton 与 vout，自然实现 Ton ≈ (Vout/Vin)/fsw，输入电压变化时开关频率基本恒定。",
                        "同步互补开关 S_HS（gate_hs）与 S_LS（gate_ls），可串联 Deadtime 模块加入死区。"
                    ]
                },
                {
                    "heading": "2. 稳定性判据（防次谐波双脉冲）",
                    "points": [
                        "经典纹波稳定条件：输出电容 ESR 时间常数 τ_esr = ESR * C_out 需满足 ESR * C_out > Ton / 2（即 ESR > Ton / (2 * C_out)）。",
                        "若使用超低 ESR 陶瓷电容（MLCC），可适当提高 ESR 或增加外部 RC 纹波注入网络。"
                    ]
                }
            ]),
        ),
        "compensator" | "comp" | "type1" | "type2" | "type3" => (
            "compensator",
            "Type I / II / III 补偿器交互设计指南",
            "在波特图页点击「补偿设计」，可直接点选曲线放置零极点并实时预览预测环路（虚线）与运放 RC 参数。",
            json!([
                {
                    "heading": "1. 选型建议",
                    "points": [
                        "Type I（纯积分）：仅用于一阶系统或极低带宽需求，无法提供相位提升。",
                        "Type II（1 零点 + 1 极点）：适合电流模式（PCMC）或 ESR 零点较低的电压模式，最高提供 ~70° 相位提升。",
                        "Type III（2 零点 + 2 极点）：适合低 ESR 陶瓷电容电压模式 Buck，可抵消 LC 双极点 180° 相移，最高提供 ~140° 相位提升。"
                    ]
                },
                {
                    "heading": "2. 图上交互步骤",
                    "points": [
                        "在「补偿设计」面板选中要放置的 fZ1 / fP1 / fZ2 / fP2 / fUgf，直接在波特图上点击目标频率即可实时更新虚线预测曲线 T_new。",
                        "点「应用到原理图」会将补偿器作为单一 COMP 模块写入电路并自动重跑 POP + 波特图验证。"
                    ]
                }
            ]),
        ),
        "shortcuts" | "cad" | "cad_shortcuts" | "ui" | "layout" => (
            "cad_shortcuts",
            "界面布局、画布 CAD 编辑与快捷键说明",
            "VeloPWL 采用图纸 / 分屏 / 波形三态工作台，支持 8px/16px 网格对齐与多窗口同步示波器。",
            json!([
                {
                    "heading": "1. 视图与导航快捷键",
                    "points": [
                        "1：纯图纸全屏；2：上下分屏；3：整页波形视图（另支持点右上角 ↗ 在独立窗口双屏同步）。",
                        "V：选择/拖拽工具；P：探针工具；R：立即运行仿真；?：打开完整快捷键说明。",
                        "Ctrl+Z / Ctrl+Y（或 Ctrl+Shift+Z）：撤销 / 重做；Delete：删除选中元件。"
                    ]
                },
                {
                    "heading": "2. 画布编辑技巧",
                    "points": [
                        "左上角工具条支持「框选」「重排」（自动避让布线）「8px/16px 网格切换」「旋转/镜像/复制/删除」。",
                        "框选多个元件后可一键打包为可折叠的子电路宏（Subcircuit）并复用。",
                        "顶部原理图下拉菜单中，「我的工程」可保存/删除自定义电路，内置参考样例收纳在「默认」文件夹内。"
                    ]
                }
            ]),
        ),
        "plugins" | "simplis" | "plugins_simplis" | "import" | "export" => (
            "plugins_simplis",
            "插件系统与 SIMPLIS / SPICE 导入导出",
            "支持社区扩展插件（Plugin SDK v1）以及 SIMetrix/SIMPLIS 与 SPICE 双向协作。",
            json!([
                {
                    "heading": "1. 社区插件入口",
                    "points": [
                        "点顶栏拼图图标打开「插件管理」，支持安装本地目录或 .zip 插件包，并可一键生成插件脚手架。",
                        "内置 2 个官方参考插件：COT 控制工具箱（模板/宏）与 RC 吸收缓冲器/热设计面板。"
                    ]
                },
                {
                    "heading": "2. SIMPLIS / SPICE 互通",
                    "points": [
                        "支持导入/导出 SIMetrix/SIMPLIS .sxsch / .sxcmp / .wxsch（含时钟源、Type I-III 补偿器与 .pop 分析卡片），以及导出标准 SPICE / LTspice 网表。"
                    ]
                }
            ]),
        ),
        "elements" | "elements_schema" | "schema" | "ptc" => (
            "elements_schema",
            "支持元件库与 AI 协同设计（PTC 模式）说明",
            "支持功率器件、模拟/数字控制模块与纯 Rust 沙箱 PTC 一键电路综合验证。",
            json!([
                {
                    "heading": "1. 完整元件类别",
                    "points": [
                        "功率级：电阻 R、电容 C（支持 ESR/ESL/IC）、电感 L（支持 DCR/饱和电流 i_sat,l_sat/IC）、二极管 D、PWL 开关（时钟或信号控制，支持开关损耗 t_rise/t_fall/c_oss）、独立电压/电流源（DC/Pulse/Sin/PWL）、VCVS/VCCS、理想变压器。",
                        "控制与逻辑：比较器（含滞回）、锯齿波、加法器（多端可配权）、增益、积分器、限幅器、Type I-III 补偿器、SR 锁存器、死区驱动 Deadtime、AND/OR/NAND/NOR/XOR/NOT 逻辑门、网络标签。"
                    ]
                },
                {
                    "heading": "2. ⚡ PTC 模式",
                    "points": [
                        "对话输入栏开启「⚡ PTC」后，Agent 可在本地安全沙箱内用一次脚本完成参数计算、整图落图、瞬态/POP/波特图验算与闭环调参，大幅提升从零设计的成功率与速度。"
                    ]
                }
            ]),
        ),
        "troubleshooting" | "debug" | "error" => (
            "troubleshooting",
            "常见问题快速排查手册",
            "遇到仿真不收敛、波形异常或扫频失败时，按以下顺序定位：",
            json!([
                {
                    "heading": "1. 快速定位清单",
                    "points": [
                        "① 看顶栏健康状态点与诊断提示：确认无悬空节点或未定义参数 $Param。",
                        "② 看「示波器 → 瞬态」：若波形发散或出现大小波（次谐波），说明环路或纹波裕度不足，可查「稳定性」页 Floquet 乘子 |λ|max。",
                        "③ 波特图全 0 dB 或空白：检查 Bode 探针是否误选了 v(vref)，应改为 v(vout)；检查 ~AC 源是否为 VREF。",
                        "④ 瞬态波形太密看不清：将窗口设为「末 4 周期」或「末 8 周期」，并适当调小 hMax（如 500kHz 电路用 5n~20n）。"
                    ]
                }
            ]),
        ),
        _ => (
            "overview",
            "VeloPWL 电源电子工作台导览",
            "VeloPWL 是一款 AI 原生高速分段线性（PWL）电力电子仿真与环路设计工作台，可秒级完成稳态 POP、瞬态、波特图、稳定性与补偿器综合。",
            json!([
                {
                    "heading": "工作台五大区域",
                    "points": [
                        "顶部控制栏：切换/保存/新建原理图（样例收纳在「默认」文件夹）、运行仿真 (R)、切换「图纸/分屏/波形 (1/2/3)」、实时输出遥测与健康指示灯、设计向导、插件、快捷键 (?)。",
                        "左侧元件库：点左栏切换按钮展开，支持点击放置功率/控制/逻辑器件及子电路宏。",
                        "中央原理图画布：8px/16px 精准网格、拖拽连线、自动避让重排、探针点测 (P)。",
                        "底部仿真面板：示波器（POP 稳态 / 瞬态 / FFT / 标尺 / 数学计算器）、波特图（Gvd/Gvr/T(s) + Type I-III 交互补偿设计）、稳定性（Floquet 极点与阻尼分析）。",
                        "右侧面板：元件属性检查器 / AI 协同与领航向导（支持 ⚡ PTC 从零设计电路、实时排查与界面联动）。"
                    ]
                },
                {
                    "heading": "你可以直接让我帮你做什么？",
                    "points": [
                        "「解释我现在看到的波形 / 为什么波特图扫不出？」—— 我会结合你当前的界面状态直接定位并可一键帮你切页面/改配置。",
                        "「从零设计一个 18V→1V 20A 500kHz ACOT Buck」—— 我会用 PTC 自动计算参数、落全图并验证稳态与波特图。",
                        "「帮我设计 Type III 补偿器把相位裕度调到 60°」—— 我会计算零极点并直接更新到画布。"
                    ]
                }
            ]),
        ),
    };

    json!({
        "topic": resolved_topic,
        "title": title,
        "summary": summary,
        "sections": sections,
        "availableTopics": [
            "overview",
            "bode_ac",
            "pop_transient",
            "acot_cot",
            "compensator",
            "cad_shortcuts",
            "plugins_simplis",
            "elements_schema",
            "troubleshooting"
        ]
    })
}
