# VeloPWL

**简体中文** | [English](./README.en.md)

VeloPWL 是用于电力电子设计的分段线性仿真器。你可以在原理图上修改参数、检查稳态与瞬态波形，并验证补偿器设计。求解器和波形计算使用 Rust，工作台使用 React 与 WebAssembly。

**v0.6.1** · [Windows x64 安装包](https://github.com/Liuxd-1230/VeloPWL/releases/download/v0.6.1/VeloPWL-Setup-v0.6.1-windows-x86_64.exe) · [便携版 ZIP](https://github.com/Liuxd-1230/VeloPWL/releases/download/v0.6.1/VeloPWL-v0.6.1-windows-x86_64.zip) · [SHA-256 校验值](https://github.com/Liuxd-1230/VeloPWL/releases/download/v0.6.1/SHA256SUMS.txt) · [更新说明](https://github.com/Liuxd-1230/VeloPWL/releases/tag/v0.6.1)

> **源码可用（source-available）（仅限非商业用途）**：本项目采用 **VeloPWL Non-Commercial Software License (v1.0)**（详见 [LICENSE](./LICENSE)）。允许免费用于个人学习、高校教学与非商业科研；**未经书面授权，严禁任何形式的商业使用**。

![VeloPWL · Buck 12 V → 5 V](docs/workbench.png)

SIMPLIS、SIMetrix 等商标归各自权利人所有。格式兼容说明仅用于识别文件类型，不代表官方认可或完整兼容。

---

## 试用 0.6.1

打开内置的 **Buck 12V→5V CCM**，点击 **运行**，在示波器中查看 `v(vout)` 和 `i(L1)`。编辑原理图和运行仿真无需配置模型。

| 想做什么 | 操作 |
| --- | --- |
| 整理原理图 | 选中需要保留位置的器件，点击图钉，再点 **重排**。重排会重置手动走线，可撤销。 |
| 让 Agent 分区 | 在 **Agent → 模型 & MCP** 配置支持工具调用的模型，发送“把 L1 和 C1 放进输出滤波分区，保持连线不变”。点 **对照** 检查草稿，再选择应用或丢弃。 |
| 继续上次对话 | 切换图纸时对话会保留。点击历史图标重开或删除会话，点 **＋** 开始新对话。Agent 创建的新图独立保存。 |
| 查看模型用量 | 点击输入框下方的柱状图，分别开启上下文、缓存命中率、输入和输出。缺失的数据显示为“—”，窗口上限可手动填写。 |

**稳态调参预览**　展开 **稳态调参**，选择占空比 `D`，填入范围 `0.3–0.6`、Vout `5.00–5.15 V`、峰峰纹波上限 `5 mV`，直接发送。每次试探都由本地 POP 求解器复算，达标后才可应用。该模式每次调整一个参数，只验证当前工况的稳态指标。

[对话、用量与草稿验收](./docs/agent-drafts.md) · [分区、固定器件与自动布线](./docs/schematic-regions.md)

## 核心能力

### 1. 高速 PWL 电力电子仿真引擎（`velopwl-core`）
- **事件驱动 PWL 瞬态引擎**：改进节点分析（MNA）结合后向欧拉（BE）/ 梯形法（TR）积分，通过事件二分法定位开关切换与二极管过零点，多二极管 LCP 活动集求解。
- **周期稳态（POP）求解**：阻尼牛顿打靶法迭代求解周期稳态，支持自定义展示周期数（默认 5 个开关周期），并同步提取 Floquet 单值矩阵。
- **开关电路直接 AC 扫频**：基于采样数据 / Floquet 小信号线性化，直接扫描开环控制-输出 $G_{vd}(s)$、闭环参考-输出 $G_{vr}(s)$ 与闭环环路增益 $T(s)$，支持高信噪比双向相位解缠绕。
- **定量稳定性与动态健康诊断**：提取 Floquet 特征值谱 $|\lambda|_{\max}$、主导阻尼比 $\zeta$、倍周期 / 次谐波振荡检测（$\lambda \to -1$）、单周期多跳颤振诊断及右半平面零点（RHPZ）识别。
- **物理器件保真度**：
  - 电容原生 **ESR / ESL** 寄生参数；电感原生 **DCR** 与平滑磁芯**软饱和**模型（`i_sat`、`l_sat`）。
  - MOSFET / 开关管**开关交叠损耗与 $C_{\text{oss}}$ 动态损耗**（`t_rise`、`t_fall`、`c_oss` → `loss_breakdown.switch_sw_w`）。
  - 4 端口耦合**变压器**（`n_ratio`、`lm`、`lk`、`dcr`）、支路电流采样 `i(dev)`、互补**死区驱动**（`t_dead`）以及 7 种数字逻辑门（`and`、`or`、`nand`、`nor`、`xor`、`not`、`sr_latch`）。
- **统一 Type I / II / III 补偿器模块（`Element::Compensator`）**：
  - 原理图上合并为单一模块（`vref+`、`vfb−` → `out`），内部实现 A 稳定的 1/2/3 阶串联状态空间动力学与抗饱和限幅。
  - 内置 **Venable K-Factor** 自动综合，并实时反算标准反相运放 RC 器件 BOM（`R1`、`R2`、`R3`、`C1`、`C2`、`C3`）。
- **多核并行分析引擎（`rayon`）**：
  - 参数扫描（`sweep_params`）、**蒙特卡洛（Monte Carlo）** 容差良率与最坏情况分析（`run_monte_carlo`）、汉宁窗 **Radix-2 FFT**（DC、基波 $f_1$、THD%、$f_1/2$ 次谐波分量）、波形 A/B 标尺测量与多参数**设计优化器**（`optimize_design`）。

### 2. 现代 Web EDA 工作台（`web/` + `velopwl-server`）
- **CAD 级自由绘制原理图编辑器**：
  - 支持 90° 旋转（`R`）、水平/垂直镜像（`X`/`Y`）、16 px 网格对齐、框选多选（`Shift+拖拽` 或框选开关）、对齐与等距分布、批量移动、复制粘贴（`Ctrl+C`/`Ctrl+V`/`Ctrl+D`）与批量删除。
  - **无线网络标签与全局电源端口（`Element::NetLabel`）**：支持 `Flag`、`VCC`、`GND`、`IN`、`OUT`，无须跨画布拉线即可清晰互连远端节点。
  - **通道自动布局布线（`autoRouter.ts` + `OrthogonalEdge`）**：控制级采用 Sugiyama 重心排序分层，功率级与控制级之间预留独立**中央/下方布线走廊**与区间轨道分配（16 px 轨道间距），反馈抽头自动从母线外延避障，异网正交交叉处自动绘制半圆跨线桥，支持画布一键 **重排** 与手动拖拽导线拐点。
  - **层次化子电路宏封装**：框选 2 个及以上元件一键打包为可折叠/展开的 IC 宏模块，自动推导边界引脚并可存入本地**子电路宏库**跨工程复用，仿真时使用展平后的网表。
  - **SIMetrix / SIMPLIS（`.sxsch` / `.sxcmp` / `.wxsch`）与 SPICE / LTspice 双向互导**：支持直接导入真实 SIMetrix/SIMPLIS 原理图与 `.sxcmp` 子组件（同时支持 `Netnames` 与几何导线并查集重建 + 并联理想电容自动补齐 `1 mΩ` ESR），并支持导出为 `.sxsch`、`.sxcmp`、`.wxsch`、SPICE `.cir` 及 LTspice `.asc`（`export_netlist`）。
  - 垂直接地符号、T 型节点焊点、28+ 功率/端口/控制/逻辑矢量符号、撤销/重做、SVG 矢量图导出与本地工程库。
- **电源设计向导（Spec-to-Circuit）与工程评审报告**：
  - 输入电气规格（`Vin / Vout / Iout / fsw / 纹波 / 相位裕度 / 负载阶跃`），自动选择拓扑（`Buck` / `Boost` / `Flyback`）、选型 $L/C/\text{ESR}/\text{DCR}$、综合闭环 Type II/III 补偿与运放 RC BOM，并一键完成 POP + Bode + 稳定性 + 负载阶跃 + 蒙特卡洛全链路签核（`synthesize_converter`）。
  - 一键生成 **工程设计评审报告**（`generate_design_report`），支持导出 Markdown（`.md`）及内嵌原理图 SVG、签核评分卡与完整 BOM 的独立可打印 HTML/PDF。
- **多窗口示波器、交互式波特图与稳定性 Dock**：
  - 支持分图/合图同步缩放 `uPlot` 波形窗、电压/电流/信号探针（`P`）、波形数学计算器（`ƒx`）、A/B 双标尺、FFT 频谱与 CSV 导出。
  - **交互式波特图零极点设计器与运放 RC 实时预览**：可在波特图上直接点击放置 `f_ugf / fz1 / fp1 / fz2 / fp2`，绿色虚线实时叠加预测补偿后的环路增益 $T_{\text{new}}(s)$，并同步预览运放 RC 电路与阻容参数，一键应用回原理图 `COMP` 模块。
  - **稳态起始的动态阶跃验证器**：基于 POP 稳态初始化的负载阶跃 / 线电压阶跃瞬态测试，自动统计下冲、过冲、恢复时间与电感峰值电流。

---

## 快速开始

### Windows 安装与更新

运行上方安装包，或将便携版完整解压后启动 `VeloPWL.exe`。

- 默认用户级免 UAC 安装至 `%LOCALAPPDATA%\VeloPWL`，附带开始菜单、桌面快捷方式与标准卸载程序，双击启动 WebView2 桌面窗口。如果 WebView2 无法初始化，程序会提示原因并使用默认浏览器打开。也可运行 `VeloPWL.exe --browser` 直接使用浏览器。
- 远程更新要求构建时固定 Ed25519 公钥，并验证版本、平台和 ZIP 的 SHA-256 签名。未配置公钥或验签失败时，请使用手动安装。
- 本地打包发布命令：`pwsh -File packaging/build-release.ps1`（在 `dist-release/` 下生成 `.exe` 安装包、便携 `.zip`、`manifest.json` 与 `SHA256SUMS.txt`）。

### 从源码编译并启动

#### Windows PowerShell

准备 Rust、Node.js 20+ 和 npm。

```powershell
cargo build --release -p velopwl-server -p velopwl-mcp
rustup target add wasm32-unknown-unknown
npm --prefix web ci
npm --prefix web run build
.\target\release\velopwl-server.exe --host 127.0.0.1 --port 3001 --static-dir web\dist
```

控制台打印 `VELOPWL_SERVER_LISTENING` 后，浏览器打开 `http://127.0.0.1:3001` 即可。  
如需前端热更新开发，可在 `web/` 目录下执行 `npm run dev`（Vite 自动代理 `/api` 与 `/ws` 到 `127.0.0.1:3001`）。

#### Linux / macOS

准备 Rust、Node.js 20+ 和 npm。macOS 需安装 Xcode 命令行工具。Linux 桌面构建需要 GTK 和 WebKitGTK，以下依赖命令适用于 Ubuntu。

```sh
# Ubuntu only
sudo apt-get install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev
# Linux / macOS
rustup target add wasm32-unknown-unknown
npm --prefix web ci
npm --prefix web run build
cargo build --release -p velopwl-desktop -p velopwl-server -p velopwl-mcp
./target/release/VeloPWL
# Browser
./target/release/velopwl-server --host 127.0.0.1 --port 3001 --static-dir web/dist
```

### 内置 Agent 与外部 MCP

内置 Agent 通过 `/api/agent/pi/stream` 在独立草稿中处理改动。可在模型设置中使用 `$OPENAI_API_KEY` 等环境变量引用。使用远程模型时，指令、近期对话和相关电路数据会发送给所选服务商。对话历史按浏览器和站点保存在本机，每个会话最多保留最近 160 条消息。刷新后可恢复对话，待确认草稿仅保留在内存中。

外部 MCP 客户端可直接修改实时画布。若外部更新与未保存的本地修改冲突，可选择接收或忽略。

#### MCP 客户端配置（`mcpServers` · 共 29 个工具）

在 MCP 客户端配置中添加如下项（设置 `VELOPWL_SERVER_URL` 后，MCP 调用可直接驱动已打开的 Web 画布实时绘图与仿真）：

```json
{
  "mcpServers": {
    "velopwl": {
      "command": "%LOCALAPPDATA%\\VeloPWL\\velopwl-mcp.exe",
      "args": [],
      "env": {
        "VELOPWL_SERVER_URL": "http://127.0.0.1:3001"
      }
    }
  }
}
```

> 若从源码编译，可将 `command` 替换为你的 `<项目目录>\\target\\release\\velopwl-mcp.exe`（或直接从界面右上角 `Agent → 模型 & MCP` 一键复制本机真实路径）。

**MCP 工具清单（29 个）**

- **实时画布与原理图编辑（13）**：`get_schematic`、`new_schematic`、`set_schematic`、`add_element`、`update_element`、`remove_element`、`transform_element`、`manage_subcircuit`、`set_regions`、`connect_pins`、`add_port`、`set_parameter`、`run_simulation`
- **仿真、综合、报告与导入导出（16）**：`validate_circuit`、`run_pop`、`run_transient`、`run_ac_bode`、`sweep_params`、`analyze_stability`、`run_monte_carlo`、`design_compensator`、`run_fft_spectrum`、`measure_waveform`、`optimize_design`、`run_step_response`、`synthesize_converter`、`generate_design_report`、`export_netlist`、`import_model`

---

## 工作区架构

- `crates/velopwl-ir` — CircuitIR 0.1.0 数据模型、JSON Schema 快照、拓扑校验与实时 IR 编辑操作。
- `crates/velopwl-core` — MNA、BE/TR 分段线性瞬态求解器、POP 打靶、Floquet AC 扫频、稳定性分析、蒙特卡洛、Type I/II/III 补偿器综合、FFT 与并行优化器。
- `crates/velopwl-importer` — SPICE / SIMetrix / SIMPLIS（`.sxsch`/`.sxcmp`/`.wxsch`）导入导出与 Datasheet-to-PWL 拟合。
- `crates/velopwl-mcp` — MCP stdio 服务端（`JSON-RPC 2.0`）与无头 CLI（**29 个工具**，支持自动转发至运行中的 `velopwl-server` 画布）。
- `crates/velopwl-server` — Axum REST + WebSocket 后端、LLM 环境变量代理、GitHub Releases 远程 OTA 升级引擎与画布同步桥。
- `web` — Vite + React 19 + TypeScript + `@xyflow/react` + `uPlot` 前端工作台。
- `packaging` — Windows Inno Setup 6 安装包脚本与一键发布打包脚本。
- `xtask` — 自动化门禁测试套件（`m0` 至 `m9`）与 Schema 生成器。

---

## 内置示例电路（`examples/`）

| 示例 ID | 拓扑与特性说明 |
|---|---|
| `m1_buck_12v5v_ccm` | 12V → 5V 开环 Buck（CCM） |
| `m1_buck_12v5v_dcm` | 12V → 5V 开环 Buck（DCM） |
| `m3b_buck_closed_loop` | 12V → 5V 电压模式闭环 Buck |
| `m5_boost_12v24v_ccm` | 12V → 24V Boost CCM（RHPZ 相位跌落与效率损耗拆解） |
| `m5_buck_load_step` | 带电容 ESR/ESL、电感 DCR 与脉冲负载阶跃的闭环 Buck |
| `m7_flyback_48v12v_ccm` | 48V → 12V 隔离反激 Flyback CCM（4 端口耦合变压器） |
| `m7_buck_pcmc_slope` | 12V → 7.5V 峰值电流模式控制（PCMC）与可调斜坡补偿（`$Mslope`） |
| `m8_sync_buck_12v3v3_deadtime` | 12V → 3.3V 同步 Buck（80 ns 互补死区驱动与体二极管） |
| `m9_buck_type3_compensator` | 12V → 5V 闭环 Buck（统一 `COMP1` Type III 补偿模块、开关损耗与电感软饱和） |

---

## 门禁验证里程碑

| 里程碑 | 覆盖范围 | 状态 |
|---|---|---|
| `m0` | 工作区骨架 + CircuitIR 0.1.0 Schema + 拓扑校验 | PASS |
| `m1` | 事件驱动 PWL 瞬态仿真引擎 | PASS |
| `m2` | POP 稳态打靶 + 开关电路直接 AC 扫频 | PASS |
| `m3a` | MCP stdio 服务端 + 无头 CLI | PASS |
| `m3b` | 闭环电压模式 PWM + SPICE / Datasheet 导入器（`import_model`） | PASS |
| `m4` | Axum REST/WS 后端 + Web EDA 工作台 | PASS |
| `m5` | 通用探针、Pulse/PWL/Sin/VCVS/VCCS、效率损耗拆解、闭环 $T(s)$、Boost RHPZ 与负载阶跃 | PASS |
| `m7` | 4 端口耦合变压器（Flyback）、支路电流采样 `i(dev)`、PCMC 斜坡补偿、A/B 标尺与 CSV 导出 | PASS |
| `m8` | 互补死区驱动（Sync Buck）、并行蒙特卡洛良率分析、Radix-2 FFT 与 SVG 矢量导出 | PASS |
| `m9` | 统一 Type I/II/III 补偿器 + 交互式波特图零极点 RC 设计器、饱和电感、开关/$C_{\text{oss}}$ 损耗与人机统一工具 | PASS |
| `m10` | 基于 POP 稳态的负载/线电压阶跃验证器（`run_step_response`）与四合一分析弹窗 | PASS |
| `m11` | CAD 级原理图编辑器（旋转镜像、框选、复制粘贴、无线网络标签、导线拐点拖拽、可折叠子电路宏库、25 个统一工具） | PASS |
| `m12` | 电源设计向导 + MD/PDF 工程评审报告、CAD 对齐分布、Sugiyama 通道布线与跨线桥、SIMetrix/SIMPLIS（`.sxsch`/`.sxcmp`/`.wxsch`）双向互导、环境变量 API Key 代理、Windows 安装包与远程 OTA 升级（29 个 MCP 工具） | PASS |

可通过 `cargo xtask gate m0` ... `cargo xtask gate m9` 运行任意门禁验证。

---

## 非商业许可（License）

Copyright (c) 2026 VeloPWL Contributors.  
本项目采用 **VeloPWL Non-Commercial Software License (v1.0)**（[LICENSE](./LICENSE)）。

- **允许**：个人学习、高校教学、科学研究以及在保留署名与本协议前提下的非商业修改与再分发。
- **禁止**：未经版权方事先书面授权的任何商业使用、商业产品集成、付费咨询交付或商业化 SaaS 托管。
