# VeloPWL — M0 / M1 架构与数值设计草案 v0.1

> 状态：**待确认**（confirmation gate）。本文先固定接口与数值方案，不落实现代码；确认后按 §7 的顺序进入 M0 → M1。
> 日期：2026-12-29 · 工作目录：D:\funproject\VeloPWL

## 0. 一页结论（四个关键决定）

| # | 决定 | 一句话理由 |
|---|---|---|
| D1 | **Schema-First**：CircuitIR 的 Rust 类型、内存模型、JSON Schema 是同一份定义的三个投影（serde + schemars）。前端画布 / CLI / MCP 都只是 IR 的视图 | AI 可读、可 diff、可验证 |
| D2 | 求解器是**分片线性混合系统事件驱动**（PWL hybrid DAE）：任意两个事件之间电路严格线性，**不做器件级 Newton** | PWL 的价值就在于每段有闭式线性解；只有“找 mode”才是非线性问题 |
| D3 | 理想二极管的 mode 用 **端口 Thevenin 等效 + LCP（线性互补问题）一次性求解**，不用 if(i<0) flip / if(v>Vf) flip 的 toggling 循环 | 从数学上消除 on/off 抖动；解唯一、可残差验证 |
| D4 | 积分器 **事件后强制一步 Backward Euler，平滑段用 Trapezoidal**；TR 的历史量由 BE 步“重置” | TR 只有 A-稳定（R(∞)=−1，会振铃）；BE L-稳定但一阶。各取所长 |

目录：1 Cargo Workspace 目录树 · 2 CircuitIR JSON Schema · 3 PWL 器件抽象 · 4 事件驱动瞬态主循环 · 5 M1 数值稳定方案 · 6 可行动指标/诊断 · 7 确认后的 M0→M1 执行顺序

---

## 1. Cargo Workspace 目录树

```text
VeloPWL/
├─ Cargo.toml                         # [workspace], resolver="2"
├─ Cargo.lock
├─ rust-toolchain.toml                # channel = "stable", components: rustfmt, clippy
├─ rustfmt.toml · clippy.toml
├─ pnpm-workspace.yaml · package.json
├─ .cargo/config.toml                 # alias: xtask = cargo run -p xtask --
├─ xtask/                             # 开发工具：schema 生成 / gate / bench
│  ├─ Cargo.toml
│  └─ src/main.rs                     # cargo xtask schema, cargo xtask gate m0|m1
├─ crates/
│  ├─ velopwl-ir/                   # 1) 语义化电路 IR：唯一事实源，零 solver 依赖
│  │  ├─ Cargo.toml                   #    serde, schemars, thiserror
│  │  ├─ src/
│  │  │  ├─ lib.rs
│  │  │  ├─ model.rs                  # CircuitIR / Element / Analysis / Meta
│  │  │  ├─ params.rs                 # NumExpr: number | "$param"；求值/引用检查
│  │  │  ├─ pwl.rs                    # PwlPoint / PwlCurve（IR 层数据，无算法）
│  │  │  ├─ validate.rs               # 拓扑合法性（§2.6）
│  │  │  ├─ diagnostics.rs            # Diagnostic / Severity / DiagnosticCode
│  │  │  └─ schema.rs                 # schemars → JSON Schema
│  │  └─ tests/
│  │     ├─ validate_topology.rs       # 浮空节点 / 电压源环 / 电容环 / 电感割集 ...
│  │     └─ schema_snapshot.rs         # 生成 schema 与 docs/schema/*.json 逐字节比较
│  ├─ velopwl-core/                 # 2) 纯数值引擎：零 GUI、零 IO
│  │  ├─ Cargo.toml                   #    velopwl-ir, nalgebra, rayon, thiserror
│  │  ├─ src/
│  │  │  ├─ lib.rs                    # 公开 API: run_transient(), run_pop(), run_ac(), sweep_params()
│  │  │  ├─ netlist.rs                # CircuitIR → CompiledNetlist（节点/支路/器件全部索引化）
│  │  │  ├─ mna.rs                    # MNA 装配（G/B/C/D 分块）+ DenseLu（nalgebra）; 预留 faer 后端
│  │  │  ├─ integrate.rs              # BE / TR companion；步长自适应；方法状态机
│  │  │  ├─ lcp.rs                    # 二极管互补求解：Lemke + 枚举回退（§5.1）
│  │  │  ├─ event.rs                  # 事件函数、过零求根、EventQueue
│  │  │  ├─ transient.rs              # 事件驱动瞬态主循环（§4）
│  │  │  ├─ pop.rs                    # M2: POP 打靶法 + Newton
│  │  │  ├─ ac.rs                     # M3: 小信号扫频 / 锁相 DFT
│  │  │  ├─ metrics.rs                # vout_avg / vout_ripple_pp / il_peak / ...
│  │  │  ├─ diagnostics.rs
│  │  │  └─ devices/
│  │  │     ├─ mod.rs                  # PwlDevice trait / DeviceClass / StampCx / PwlEval
│  │  │     ├─ resistor.rs
│  │  │     ├─ capacitor.rs
│  │  │     ├─ inductor.rs
│  │  │     ├─ source.rs               # dc / pwl / sin / pulse
│  │  │     ├─ diode.rs                # 理想开关二极管（M1 主对象）
│  │  │     ├─ pwl_switch.rs           # 二态 PWL 开关（clock / signal 控制）
│  │  │     ├─ controlled_source.rs    # VCVS / VCCS
│  │  │     └─ control.rs              # comparator / sawtooth / gain / limiter / integrator / summer
│  │  └─ tests/
│  │     ├─ m1_buck_ccm.rs             # 验收门 G1
│  │     ├─ m1_buck_dcm.rs             # 验收门 G2
│  │     ├─ m1_event_zero_cross.rs     # 过零插值精度
│  │     ├─ m1_diode_chatter.rs        # 无 toggling 死循环 / 残差=0
│  │     └─ m1_gate.rs                 # 统一门禁入口
│  ├─ velopwl-importer/             # 3) 开放器件输入（M3）
│  │  ├─ src/{lib.rs, simplis_text.rs, spice_lib.rs, mosfet_fit.rs, blocks.rs}
│  │  └─ tests/fixtures/*.lib
│  ├─ velopwl-mcp/                  # 4) 无头 CLI + MCP Server
│  │  ├─ src/{main.rs, cli.rs, server.rs, tools.rs, downsample.rs}
│  │  └─ tests/mcp_e2e.rs
│  └─ velopwl-server/               # 5) axum 本地后端：REST + WS 流
│     ├─ src/{main.rs, app.rs, state.rs, ws.rs, jobs.rs}
│     └─ tests/api.rs
├─ web/                               # Vite + React + TS + Tailwind + shadcn/ui + @xyflow/react + uPlot
│  ├─ package.json · vite.config.ts · tailwind.config.ts · index.html
│  └─ src/
│     ├─ main.tsx · App.tsx
│     ├─ design/tokens.css            # #0B0D10 画布、通道色（见 §6）
│     ├─ store/{circuit.ts, sim.ts, ui.ts}    # zustand
│     ├─ api/{client.ts, ws.ts}
│     ├─ components/schematic/{CircuitCanvas.tsx, nodes/*.tsx, edges/OrthogonalEdge.tsx, layout/autoLayout.ts, ProbeBubble.tsx}
│     ├─ components/waveform/{Scope.tsx, BodePlot.tsx, CursorLayer.tsx, ChannelLegend.tsx}
│     └─ components/review/{DiffPanel.tsx, OverlayCompare.tsx}
├─ docs/{adr/, design/, schema/circuit-ir-0.1.0.schema.json}
├─ examples/{m1_buck_12v5v_ccm.circuit.json, m1_buck_12v5v_dcm.circuit.json, ...}
└─ scripts/                            # 开发脚本（schema 检查、压测）
```

### 1.1 依赖方向（编译期强制，只允许向下）

```text
velopwl-ir        ← serde, schemars, thiserror                 （纯数据，无算法、无 IO）
velopwl-core      ← velopwl-ir, nalgebra, rayon, thiserror   （无 web、无 mcp、无 tokio）
velopwl-importer  ← velopwl-ir, velopwl-core
velopwl-mcp       ← velopwl-core, velopwl-ir, velopwl-importer, clap, tokio, mcp sdk
velopwl-server    ← velopwl-core, velopwl-ir, velopwl-importer, axum, tokio
web                 ← 只通过 HTTP/WS 与 velopwl-server 交互（不 import Rust）
xtask               ← 只读各 crate 的 schema / test 入口
```

一条硬规则：velopwl-core 不做文件 IO、不读环境变量、不打印；所有输入输出对象均 Serialize，同一 (IR, options) 逐字节确定性可复现（遍历一律用 Vec/BTreeMap，不用 HashMap 决定顺序）。

根 Cargo.toml 草案：

```toml
[workspace]
resolver = "2"
members = ["crates/velopwl-ir", "crates/velopwl-core", "crates/velopwl-importer", "crates/velopwl-mcp", "crates/velopwl-server", "xtask"]

[workspace.dependencies]
serde = { version = "1", features = ["derive"] }
serde_json = "1"
schemars = "0.8"
thiserror = "1"
nalgebra = { version = "0.33", default-features = false, features = ["std"] }
rayon = "1.10"
clap = { version = "4", features = ["derive"] }
axum = "0.7"
tokio = { version = "1", features = ["full"] }
```

---

## 2. CircuitIR JSON Schema 草案（schemaVersion = 0.1.0）

### 2.1 设计约束

- 规范格式是 JSON，扩展名 *.circuit.json；TOML 仅作为可选的 1:1 表层语法（同一 serde 树）。
- 字段一律 camelCase；枚举用 internally tagged（kind / type）；数值除字面量外可写 "$paramName" 引用 parameters（v0.1 只支持单个 $name，算术表达式留到 v0.2）。
- elements / analyses 是数组不是对象：保序、可 diff；每个 element 必须有全局唯一 id。
- 顶层必须有 schemaVersion。JSON Schema 由 schemars::schema_for!(CircuitIR) 生成，cargo xtask schema 写入 docs/schema/circuit-ir-0.1.0.schema.json，CI 做逐字节 snapshot；改 schema 必须 bump 版本。
- deny_unknown_fields：拼错字段立刻报 schema 错，不做静默忽略（AI 自纠错友好）。

### 2.2 完整实例：M1 验收用 12V→5V 开环 Buck（CCM）

```json
{
  "schemaVersion": "0.1.0",
  "meta": { "name": "m1-buck-12v5v-ccm", "tags": ["M1", "acceptance"] },
  "parameters": {
    "Vin": 12.0, "D": 0.4166666666666667, "fsw": 200000.0,
    "L": 4.7e-5, "C": 2.2e-4, "Rload": 5.0
  },
  "nodes": ["gnd", "vin", "sw", "vout"],
  "ground": "gnd",
  "elements": [
    { "id": "V1", "kind": "vsource", "p": "vin", "n": "gnd",
      "waveform": { "type": "dc", "value": "$Vin" } },
    { "id": "S1", "kind": "pwl_switch", "p": "vin", "n": "sw",
      "on": { "r": 0.05 }, "off": { "r": 1.0e7 },
      "control": { "type": "clock", "freq": "$fsw", "duty": "$D", "phaseDeg": 0.0 } },
    { "id": "D1", "kind": "diode", "anode": "gnd", "cathode": "sw",
      "vf": 0.3, "ron": 0.02, "roff": 1.0e8 },
    { "id": "L1", "kind": "inductor", "p": "sw", "n": "vout", "l": "$L", "ic": 0.0 },
    { "id": "C1", "kind": "capacitor", "p": "vout", "n": "gnd", "c": "$C", "ic": 0.0 },
    { "id": "R1", "kind": "resistor", "p": "vout", "n": "gnd", "r": "$Rload" }
  ],
  "analyses": [
    { "id": "tran", "kind": "transient", "tEnd": 1.5e-2, "hInit": 1.0e-9,
      "hMin": 1.0e-12, "hMax": 1.0e-7, "metricsWindowCycles": 4,
      "probes": ["v(vout)", "i(L1)", "v(sw)"] }
  ]
}
```

> 备注：D = 5/12 的含损耗 CCM 理论值见 §5.4；ic 省略时默认 0；v(sw) 即 sw 节点电压。
> `tEnd` 已按 §5.4 v0.2 修订：CCM 1.5e-2（15ms）。`metricsWindowCycles` 表示只有最后 N 个完整开关周期参与 `metrics` 统计（默认 4）；DCM 示例见 examples/m1_buck_12v5v_dcm.circuit.json（tEnd=4.0e-2）。


### 2.3 JSON Schema 骨架（schemars 0.8 生成，draft-07，节选）

```json
{
  "$schema": "https://json-schema.org/draft/2020-12/schema",
  "$id": "https://velopwl.dev/schema/circuit-ir-0.1.0.json",
  "title": "VeloPWL CircuitIR",
  "type": "object", "additionalProperties": false,
  "required": ["schemaVersion", "nodes", "ground", "elements", "analyses"],
  "properties": {
    "schemaVersion": { "const": "0.1.0" },
    "meta": { "$ref": "#/$defs/Meta" },
    "parameters": { "type": "object", "additionalProperties": { "type": "number" } },
    "nodes": { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
    "ground": { "type": "string" },
    "signals": { "type": "array", "items": { "type": "string" }, "uniqueItems": true },
    "elements": { "type": "array", "items": { "$ref": "#/$defs/Element" } },
    "analyses": { "type": "array", "items": { "$ref": "#/$defs/Analysis" } }
  },
  "$defs": {
    "NumExpr": { "oneOf": [ { "type": "number" },
      { "type": "string", "pattern": "^\\$[A-Za-z_][A-Za-z0-9_]*$" } ] },
    "PwlPoint": { "type": "object", "additionalProperties": false,
      "required": ["x", "y"], "properties": { "x": { "type": "number" }, "y": { "type": "number" } } },
    "PwlCurve": { "type": "object", "required": ["points"],
      "properties": { "points": { "type": "array", "minItems": 1, "items": { "$ref": "#/$defs/PwlPoint" } },
        "extrapolation": { "enum": ["linear", "clamp", "error"], "default": "linear" } } },
    "Element": { "oneOf": [ { "$ref": "#/$defs/Resistor" }, { "$ref": "#/$defs/Capacitor" },
      { "$ref": "#/$defs/Inductor" }, { "$ref": "#/$defs/Vsource" }, { "$ref": "#/$defs/Isource" },
      { "$ref": "#/$defs/Diode" }, { "$ref": "#/$defs/PwlSwitch" } ] },
    "Diode": { "allOf": [ { "$ref": "#/$defs/ElementBase" },
      { "properties": { "kind": { "const": "diode" }, "anode": { "type": "string" },
        "cathode": { "type": "string" }, "vf": { "$ref": "#/$defs/NumExpr" },
        "ron": { "$ref": "#/$defs/NumExpr" }, "roff": { "$ref": "#/$defs/NumExpr" } },
        "required": ["kind", "anode", "cathode", "vf", "ron", "roff"] } ] },
    "PwlSwitch": { "allOf": [ { "$ref": "#/$defs/ElementBase" },
      { "properties": { "kind": { "const": "pwl_switch" }, "p": { "type": "string" }, "n": { "type": "string" },
        "on": { "$ref": "#/$defs/OnOff" }, "off": { "$ref": "#/$defs/OnOff" },
        "control": { "$ref": "#/$defs/SwitchControl" } },
        "required": ["kind", "p", "n", "on", "off", "control"] } ] }
  }
}
```

### 2.4 Element 一览（v0.1）

| kind | 必填字段 | 可选 | 说明 |
|---|---|---|---|
| resistor | p,n,r | — | i = (v_p−v_n)/r |
| capacitor | p,n,c | ic | 动态态 v_C；TR 历史另存 |
| inductor | p,n,l | ic | 动态态 i_L（MNA 支路电流未知量） |
| vsource | p,n,waveform | — | 电压源；branch unknown |
| isource | p,n,waveform | — | 电流源 p→n |
| diode | anode,cathode,vf,ron,roff | model | 二段 PWL 二极管（M1 的**理想开关**；ron→0 的极限由 LCP 处理） |
| pwl_switch | p,n,on,off,control | vth | 二态 PWL 开关；on.r / off.r；control.type = clock 或 signal |
| vcvs / vccs | cp,cn,p,n,gain | — | 受控源，控制量可为节点电压或信号 |
| comparator | out,inp,inn,voh,vol | hyst | 信号域：理想比较器（带迟滞） |
| sawtooth | out,freq,amp,offset,phaseDeg | — | 锯齿波载波 = 时间函数 |
| gain / limiter / integrator / summer | out,in,... | — | 控制环路的线性/PWL 积木（M2 用） |

**Waveform**：{type:"dc",value} | {type:"pwl",points,repeat?} | {type:"sin",offset,amplitude,freq,phaseDeg} | {type:"pulse",v1,v2,delay,rise,fall,width,period}。
**SwitchControl**：{type:"clock",freq,duty,phaseDeg}（周期时间事件）或 {type:"signal",signal,vth}（阈值交叉事件）。

### 2.5 Rust 核心类型（与 JSON 一一对应，#[serde(tag="kind", rename_all="snake_case")]）

```rust
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CircuitIR {
    pub schema_version: String,
    #[serde(default)] pub meta: Meta,
    #[serde(default)] pub parameters: BTreeMap<String, f64>,
    pub nodes: Vec<String>,
    pub ground: String,
    #[serde(default)] pub signals: Vec<String>,
    pub elements: Vec<Element>,
    pub analyses: Vec<Analysis>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Element {
    Resistor(Resistor), Capacitor(Capacitor), Inductor(Inductor),
    Vsource(Vsource), Isource(Isource),
    Diode(Diode), PwlSwitch(PwlSwitch),
    Vcvs(CtrlSource), Vccs(CtrlSource),
    Comparator(Comparator), Sawtooth(Sawtooth), Gain(Gain),
    Limiter(Limiter), Integrator(Integrator), Summer(Summer),
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Diode { pub id: String, pub anode: String, pub cathode: String,
    pub vf: NumExpr, pub ron: NumExpr, pub roff: NumExpr }

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum SwitchControl {
    Clock { freq: NumExpr, duty: NumExpr, #[serde(default)] phase_deg: f64 },
    Signal { signal: String, vth: f64 },
}
```

### 2.6 拓扑合法性校验（M0 必做，全部带 code + 定位 + 修复建议）

| code | 检查 | 判据/算法 |
|---|---|---|
| IR-E001 | 节点重名 / 未知字段 | HashSet |
| IR-E002 | element 引用了不存在的 node / signal；二端器件 p==n 自环 | 查表 |
| IR-E003 | 没有 ground，或 ground 不在 nodes | 查表 |
| IR-E004 | 悬空节点（未被任何 element 引用） | 度数=0 |
| IR-E005 | **浮空节点**：DC 导通图（R、L、Vsource、闭合态开关）上该连通分量不含 ground | union-find；返回整个分量 |
| IR-E006 | **电压源环路**（KVL 约束冗余/矛盾）：仅由 vsource / vcvs / ccvs 等电压约束边组成的环 | 并查集：加边时若两端已同根 → 报该环所有 id |
| IR-E007 | **电容环路**（状态变量冗余）：先把理想电压源边收缩为超节点，剩下仅 C 边成环 | 收缩后 DFS 找 C 环 |
| IR-E008 | **电感/电流源割集**（KCL 约束冗余）：仅由 L 与 isource 组成的割集 | 商图上的割集检测 / 最小割枚举 |
| IR-E009 | 参数非法：c<0、l<0、r≤0（负阻仅限显式 allowNegativeR） | 数值域检查 |
| IR-E010 | analysis 域非法：tEnd≤0、hMin>hMax、tEnd<hMin、未知 probe | 数值域 |
| IR-E011 | $param 不存在 / 循环引用（v0.2） | 依赖图 |
| IR-E099 | 兜底：符号结构秩不足（最大匹配 < 未知量数）→ 返回亏秩未知量集合 | 二分图最大匹配 |

校验只做 velopwl_ir::validate(&CircuitIR) -> Vec<Diagnostic>：返回空 vec 才能进入 solver；验证器**不修改**输入。

### 2.7 结构化输出（Actionable Metrics & Diagnostics）

```rust
#[derive(Serialize)]
pub struct SimSummary {
    pub converged: bool,
    pub analysis: String,               // "transient" | "pop" | "ac"
    pub stats: SolveStats,              // steps, mode_pivots, events, wall_ms, ...
    pub metrics: Metrics,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Serialize)]
pub struct Metrics {
    pub mode: Option<Mode>,             // "CCM" | "DCM" | "BCM"
    pub vout_avg: f64, pub vout_ripple_pp: f64,
    pub il_peak: f64, pub il_valley: f64,
    pub switch_stress: Option<SwitchStress>, // {vds_max, id_max, p_max}
    pub fc: Option<f64>, pub phase_margin_deg: Option<f64>, pub gain_margin_db: Option<f64>,
}
```

成功示例（transient）：

```json
{ "converged": true, "analysis": "transient",
  "metrics": { "mode": "CCM", "vout_avg": 4.79384, "vout_ripple_pp": 0.0009014,
    "il_peak": 1.11742, "il_valley": 0.80012,
    "switch_stress": { "vds_max": 12.02, "id_max": 1.11742, "p_max": 13.4 },
    "fc": null, "phase_margin_deg": null, "gain_margin_db": null },
  "diagnostics": [] }
```

失败示例必须有归因、证据、建议，而不是一句 failed：

```json
"diagnostics": [{
  "code": "NUM-POP-DIVERGED", "severity": "error",
  "message": "Newton 第 7 轮发散：|G(x)|=0.413",
  "where": { "state": "i(L1)" },
  "evidence": { "iteration": 7, "residual": 0.413, "step": 0.125 },
  "suggestions": ["damping 1.0→0.5", "检查 POP trigger 是否与 clock 同相", "在 SW 节点加 1mΩ/1nF 阻尼"]
}]
```

---

## 3. PWL 器件抽象

### 3.1 PwlCurve —— 唯一的非线性原语

所有非线性都用同一种数据结构说话：**分段线性曲线** PwlCurve。求解器不认器件名字，只认曲线。

```rust
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
pub struct PwlPoint { pub x: f64, pub y: f64 }

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Extrapolation { Linear, Clamp, Error }

#[derive(Clone, Debug)]
pub struct PwlCurve { pub points: Vec<PwlPoint>, pub extrapolation: Extrapolation }
pub struct PwlEval { pub y: f64, pub slope: f64, pub segment: u32 }

impl PwlCurve {
    pub fn eval(&self, x: f64) -> PwlEval;          // 二分定位段，线性插值，返回 (y, slope, seg)
    pub fn segments(&self) -> Vec<Segment>;          // Segment { lo, hi, g, b } → i = g·v + b
    pub fn breakpoints(&self) -> &[f64];             // 段界 = 事件的候选（state event）
}
```

- PwlCurve 的 points.x 必须严格递增（validator 检查）；相邻两点定义一段，段内斜率为常数。
- 求解器内部只读 segment_at(x_prev) 的 (g,b) 做 stamp：**每个时刻都是线性**；段界越过 = 事件（§5.1.4 过零求根）。
- 二极管 = i(v) 的两段曲线：截止段 i≈v/Roff（1e8Ω），导通段 v = Vf + Ron·i。也有 i(v) 为 0 的 dead-band 段以建迟滞。

### 3.2 统一 Device 接口（velopwl-core::devices）

```rust
pub enum DeviceClass { Linear, Memory, Switch, Source, Control }

pub trait PwlDevice: Send + Sync {
    fn id(&self) -> &str;
    fn class(&self) -> DeviceClass;
    /// 把“当前 mode + 当前时间”的线性贡献压进 (A, z)：只做加法，不做迭代。
    fn stamp(&self, cx: &mut StampCx<'_>) -> Result<(), CoreError>;
    /// 本步内可能触发的状态事件函数（符号翻转 = 事件）；默认无。
    fn event_fns(&self, x: &StateView) -> SmallVec<[EventFn; 2]> { SmallVec::new() }
    /// 事件命中后把 mode 改过去（只改状态机，不解方程）。
    fn apply_event(&mut self, e: &Event);
}

pub struct StampCx<'a> {
    pub t: f64, pub h: f64, pub method: IntegrationMethod,
    pub prev: &'a StateView,             // 上一已接受时刻的 v / i / 历史量
    pub a: &'a mut DenseMatrix<f64>,      // (n+m) × (n+m)
    pub z: &'a mut DenseVector<f64>;
}
```

| 家族 | 器件 | 规律 | stamp |
|---|---|---|---|
| Linear | Resistor | i = g·v | 4 个位置加 g |
| Memory | Capacitor | i = C·dv/dt | BE: G=C/h, Ieq=(C/h)·v_prev；TR: G=2C/h, Ieq=+(2C/h)·v_prev + i_prev |
| Memory | Inductor | v = L·di/dt | 支路未知量 i_L，行：v_p−v_n − (L/h)·i_L = −(L/h)·i_prev（BE） |
| Source | vsource / isource | w(t) | 新增支路未知量 + 一行方程；pwl 波形段界也是事件 |
| Switch | Diode | 互补：i≥0, Vf−v_ak≥0, i·(Vf−v_ak)=0 | LCP 解 mode 后按 ON/OFF 线性化（§5.1） |
| Switch | PwlSwitch | 二态电阻 + clock/signal control | clock → 预排时间事件；signal → 阈值事件 |
| Control | Comparator/Sawtooth/Gain/Limiter/Integrator | 信号域等式（signals 是未知量） | signal 未知量的一行 |

> 电容 companion 统一约定：i_{k+1} = G·v_{k+1} − I_eq；BE: I_eq=(C/h)·v_k；TR: I_eq=(2C/h)·v_k + i_k（正号，与 BE 同约定）。

**核心点**：PwlDevice 里没有 newton()。所谓“非线性”被拆成两件事：①段内线性 → stamp；②跨段 → 事件函数。

---

## 4. 事件驱动瞬态求解器主循环（伪代码）

### 4.1 求解器持有的状态

```rust
pub struct StateView {
    pub t: f64,
    pub v: Vec<f64>,        // 节点电压，v[0]=gnd=0
    pub i_br: Vec<f64>,     // 支路电流未知量（vsource / inductor / diode-on）
    pub hist: Vec<Hist>,    // TR 用的历史量（每条 C 的 i_prev、每条 L 的 v_prev）
    pub mode: ModeVec,      // 每个开关/二极管当前 mode（bitvec）
}
```

### 4.2 一步的 inner 逻辑 try_step（**固定 mode 的纯线性解，不调用 LCP**）

> **时序硬规则（v0.2 修正）**：平滑时间步内**保持当前 mode 不变**做纯线性求解 → 在线性解上检测 `i_f` 或 `v_ak−Vf` 过零 → secant/二分定位精确时刻 τ → 接受 [t,τ] → **只在 τ⁺（以及 clock 边沿和初始时刻）调用 LCP 一次性求新 mode** → 下一步强制 BE。
> 不要在每个平滑步的 try_step 里先 LCP 决定 t+h 的 mode：那样 ON 态二极管在步内被 LCP 提前钳到 i_f=0 → 事件函数不变号 → bracket_secant 的过零插值失效。

```text
fn try_step(net, st, h, method) -> StepOut:
  1. 预装配：R 的 g；C/L 的 companion（由 method 决定，见 §5.2）；独立源 RHS
  2. 按 st.mode（上一已接受时刻的 mode，**步内不变**）stamp 开关：
       - diode ON: 支路方程 v_ak = Vf + Ron·i_f（i_f 为导通增量电流）
       - diode OFF: 只有永久在 G0 里的 G_off = 1/Roff（见 §5.1.2）
       - clock 控制的 PwlSwitch: 用当前区间的 state（clock 沿会在 §4.3 step 0 被夹到步边界）
  3. 拼 A x = z，LU 解 x = [v_nodes, i_br]   ← 线性解，无迭代，无 LCP
  4. 在解上算事件函数（**同当前 mode**）：
       - diode ON  → g = i_f            （g 过零 ⇒ 关断事件）
       - diode OFF → g = v_ak − Vf       （g 过零 ⇒ 开通事件）
  5. 返回 StepOut { x, ev_fn, lte }
```

### 4.3 主循环（transient.rs）

```text
fn run_transient(net, opt) -> SimResult {
    let mut st = init_state(net, opt.ic)?;        // t0: 先解 DC 工作点 → 在 t0 调 LCP 一次定初始 mode
    let mut h = opt.h_init.clamp(opt.h_min, opt.h_max);
    let mut method = Method::Be;                  // 冷启动第一步：BE

    while st.t < opt.t_end - 0.5 * opt.h_min {
        // 0) 预定的时间事件（clock 边沿、pulse 的 rise/fall）先把 h 夹到事件点
        if let Some(te) = net.schedule.next_edge_after(st.t) { h = h.min(te - st.t); }

        // 1) 固定 mode 的纯线性步（不调用 LCP）
        match try_step(net, &st, h, method) {
          Err(e) if e.retryable() => { h = (h * 0.25).max(opt.h_min); continue; }
          Ok(out) => {
            // 2) 事件检测：事件函数 g 在 (t, t+h] 上过零？（用同 mode 的线性解）
            if let Some(ev) = find_first_crossing(net, &st, &out) {
                // 3) 过零插值 τ：t + h·g(t)/(g(t) − g(t+h))（可选二分/secant 精化）
                let tau = bracket_secant(ev.g0, ev.g1, st.t, st.t + h);
                let part = try_step(net, &st, tau - st.t, method)?.unwrap();
                accept_partial(&mut st, part, tau);      // 只接受 [t, τ] 这个精确步
                // 4) **τ⁺ 是唯一允许求新 mode 的时刻**：在这里调一次 LCP
                st.mode = solve_mode_lcp(&st);            // 从 τ⁺ 的线性化网络一次解出新 mode
                apply_event(&mut st, ev);                // 记录事件（诊断/统计）
                method = Method::Be;                     // 断点后强制 BE（§5.2）
                h = (h * 0.5).max(opt.h_min);
                continue;
            }
            // 5) 接受整步 + 自适应步长 + 方法状态机
            record_wave(&mut st, &out);
            let lte = estimate_lte(&out, h);
            h = adapt_h(h, lte, opt);
            method = next_method(method, &out, opt);

            // 6) 若刚到达 clock 边沿（te==st.t）：接受后在边沿⁺ 也调一次 LCP 重定 mode，
            //    然后强制 BE 下一步（new topology 的第一 step）
            if did_reach_scheduled_edge(&st) {
                st.mode = solve_mode_lcp(&st);
                method = Method::Be;
            }
          }
        }
        if ++nstep > opt.max_steps { return SimResult::fail(Diagnostic::step_limit(...)); }
    }
    SimResult::ok(compute_metrics(&st), wave_downsample(&st))
}
```

LCP 的调用时机汇总：**t0（初始），每个状态事件 τ⁺，每个 clock/pulse 边沿⁺**。平滑步内绝不调用 LCP。

### 4.3 主循环（transient.rs）

```text
fn run_transient(net, opt) -> SimResult {
    let mut st = init_state(net, opt.ic)?;        // IC，或先解 DC 工作点（LCP 定 mode）
    let mut h = opt.h_init.clamp(opt.h_min, opt.h_max);
    let mut method = Method::Be;                  // 冷启动第一步：BE
    let mut nstep = 0u32;

    while st.t < opt.t_end - 0.5 * opt.h_min {
        // 0) 预定的时间事件（clock 边沿、pulse 的 rise/fall）先把 h 夹到事件点
        if let Some(te) = net.schedule.next_edge_after(st.t) {
            h = h.min(te - st.t);
        }

        // 1) 求解一步（含 LCP 开关解）
        match try_step(net, &st, h, method) {
          Err(e) if e.retryable() => { h = (h * 0.25).max(opt.h_min); continue; }
          Ok(out) => {
            // 2) 事件检测：事件函数 g 在 (t, t+h] 上过零？
            if let Some(ev) = find_first_crossing(net, &st, &out) {
                // 3) 过零插值 τ：t + h·g(t)/(g(t) − g(t+h))（可选 1 次 secant 精化）
                let tau = bracket_secant(ev.g0, ev.g1, st.t, st.t + h);
                let part = try_step(net, &st, tau - st.t, method)?.unwrap();
                accept_partial(&mut st, part, tau);      // 只接受 [t, τ] 这个精确步
                apply_event(&mut st, ev);                // 二极管 mode 翻转 / 开关翻转
                method = Method::Be;                     // 4) 断点后强制 BE（§5.2）
                h = (h * 0.5).max(opt.h_min);
                continue;
            }
            // 5) 接受整步 + 自适应步长 + 方法状态机
            record_wave(&mut st, &out);
            let lte = estimate_lte(&out, h);
            h = adapt_h(h, lte, opt);
            method = next_method(method, &out, opt);
          }
        }
        nstep += 1;
        if nstep > opt.max_steps { return SimResult::fail(Diagnostic::step_limit(...)); }
    }
    SimResult::ok(compute_metrics(&st), wave_downsample(&st))
}
```

事件类型 Event：

```rust
pub struct Event { pub time: f64, pub kind: EventKind, pub device: u32,
                   pub from: u8, pub to: u8 }
pub enum EventKind { ClockEdge, ThresholdCross, PwlBreakpoint, SourceStep }
```

---

## 5. M1 数值稳定性方案（核心）

### 5.1 理想二极管切换：端口 Thevenin 等效 + LCP，不做 heuristics toggling

#### 5.1.1 朴素 toggling 为什么会抖

常见写法：先假设二极管 on → 解线性系统 → 若 i<0 改 off → 再解 → 若 v>Vf 改 on → 循环。在 DCM 的边界（i≈0、v≈Vf），浮点残差让 on/off 互 flip：要么死循环，要么“第几次迭代停”决定结果。它是猜的，不是解的。M1 的验收要求“无开关振铃死循环”，所以不能靠多加容差掩盖。

#### 5.1.2 LCP 形式（k 个理想二极管）与 R_off 的统一处理

**G_off 永久在 G0 里（v0.2 修订）**：每个二极管的 `G_off = 1/R_off` 当作普通线性电导，**永久** stamp 进基础线性网络 G0（以及步内 MNA），不允许 OFF 时临时删除。这样 G0 在所有 mode 下都非奇异（每节点有泄漏通路），v_oc/R_th 始终有定义；也消除了“LCP 不含 Roff、MNA 残差却含 Roff”的 1e−12 校验不一致。

二极管的总电流分开写：`i_d = G_off·v_ak + i_f`，其中 `i_f ≥ 0` 是 LCP 变量（正偏导通增量电流；v_ak < Vf 时 i_f=0）。其它元件线性化后，对（已含 G_off 的）端口做 Thevenin 等效：

```text
v_ak = v_oc − R_th · i_f
R_th = Bᵀ G0⁻¹ B,   v_oc = G0⁻¹b0 的端口分量
```

互补条件（k 个二极管联立）：

```text
w = q + M·i_f,   q = Vf − v_oc,   M = R_th + diag(Ron)
w ≥ 0,  i_f ≥ 0,  wᵀi_f = 0
```

- 对无源网络 M 对称半正定 ⇒ Lemke 主元法（小稠密，k≤16）；失败回退枚举 2^k 个集合、取可行的最大 on 集；再失败才缩 h（NUM-LCP-FAIL）。
- **LCP 的调用时机（v0.2 修正）**：只在 t0 初始、每个状态事件 τ⁺、每个 clock/pulse 边沿⁺ 调用；**平滑步内不调用**（见 §4.2/§4.3）。
- 求完 i_f*，mode = (i_f*>0)。**解与上一时刻 mode 无关**（除边界 tie）；不存在 on/off 循环。
- 代价：对 G0 做一次 LU，再解 k 个右端（单位电流注入）得到 R_th 的各列。
- 残差验收：max_i |min(i_f,i, w_i)| ≤ 1e−12，且 ‖A x − z‖∞ ≤ 1e−12（G_off 已包含，两套残差口径一致）。

#### 5.1.3 迟滞与容差（数值护栏）

- **无量纲化**：Vscale=max|v_oc|, Iscale=Vscale/R_th_ref；LCP 用归一化后的数字。
- i_eps=1e−12·Iscale, v_eps=1e−12·Vscale；所有判据比较用这两个相对量，不用常数 0。
- **平局（tie）**：若 i≈0 且 w≈0，一律保持上一已接受 mode（latch）→ 迟滞语义，不 churn。
- 可选 hysteresis：v_on=Vf、v_off=Vf−v_hyst（模型字段），钳位差值。
- LCP 失败或有歧义时用“上一时刻 mode”做 tie-break：只影响平局，不影响非平局解的收敛。

#### 5.1.4 过零插值（精确切换时刻）

对 OFF→ON：事件函数 g = v_ak − Vf；ON→OFF：g = i_f（导通增量电流）。**当前 mode 下**在 t 与 t+h 的取值异号 → 在 [t,t+h] 求根：

```text
τ = t + h·g(t) / (g(t) − g(t+h))          // 线性轨迹下精确的 secant
必要时 1 次重解：以 h'=τ−t 解一步再修正 τ（Newton 1 步）
```

规则：
1. 取最早的事件 τ；只用 [t,τ] 的求解结果作为已接受态（accept_partial），随后到 τ⁺ 调 LCP 一次性求新 mode（apply_event 只做记录）。
2. 翻完 mode 后**下一步强制 Backward Euler**（§5.2），步长 h_restart = max(h/2, h_min)。
3. 一步内可能多个事件：只处理最早的一个，next loop 再找；MAX_EVENTS_PER_STEP=8 超限 → 缩 h。
4. **Grazing**：|g(t)|≤g_eps 且 |g(t+h)|≤g_eps 但不变号 → 不算事件，用 5.1.3 的迟滞处理，不打断步。
5. 如果 |τ−t| < h_min：直接在该时刻 apply_event（不做半截步），避免无限细切。
6. 事件时刻误差：一次线性插值 O(h²·|g″|)；再 1 次 Newton 可到 O(h³)。验收用解析 DCM 边界对比。

#### 5.1.5 防抖兜底（确定性终止，不靠信仰）

| 名称 | 规则 | 触发后的行为 |
|---|---|---|
| MAX_MODE_PIVOTS | 每个时间点 LCP 的 pivot 上限 64 | 回退枚举；再败则 h/=4 |
| CHATTER_GUARD | 同一开关窗口 1e−12 s 内 ≥4 次 mode 翻转 | 记 NUM-DIODE-CHATTER；h/=8；3 次后报错并带 trace |
| MAX_EVENTS_PER_STEP | 8 | h/=4 重来 |
| MAX_STEP_REJECTS | 20 连续 | 报 NUM-STEP-TOO-SMALL（附 t、h、元素） |
| MAX_STEPS | 4·ceil(tEnd/hMax)+20000（判死循环的合理上限，不按 hMin 算） | 报错（防死循环的最后闸门） |

**结构性保证（v0.2 修正）**：mode 只在三类离散时刻被 LCP 一次性重解（t0 初始、状态事件 τ⁺、clock/pulse 边沿⁺），平滑步内 mode 固定；不存在“迭代到收敛”的 mode，也不存在平滑步内提前 LCP 钳位致事件函数不变号的问题。因此“开关模式振荡”在数学上不可能作为合法解出现。

### 5.2 Backward Euler ↔ Trapezoidal 的切换方案

#### 5.2.1 两个 companion（h 为当前步长）

| | Backward Euler (1阶, L-稳定) | Trapezoidal (2阶, A-稳定) |
|---|---|---|
| 电容 | i_{k+1}=G v_{k+1}−I_eq, G=C/h, I_eq=(C/h)v_k | i_{k+1}=G v_{k+1}−I_eq, G=2C/h, I_eq=(2C/h)v_k + i_k（= (2C/h)(v_{k+1}−v_k)−i_k）|
| 电感 | v_{k+1} = (L/h)(i_{k+1}−i_k) → 行: v_p−v_n−(L/h)i = −(L/h)i_k | v_{k+1} = (2L/h)(i_{k+1}−i_k) − v_k → 行: v_p−v_n−(2L/h)i = −(2L/h)i_k−v_k |

#### 5.2.2 为什么必须“混合”而不是二选一

- 纯 TR：稳定函数 R(z)=(1+z/2)/(1−z/2)，z→−∞ 时 R→−1。对刚性模态不衰减，产生**交替号、不衰减的振铃**——开关事件后正是这样（拓扑切换导致方程刚性）。纯 TR 在理想开关（Roff 1e8 / Ron 0.02，刚性比 1e8）上必振。
- 纯 BE：R(z)=1/(1−z)→0（L-稳定，强衰减），但只有**一阶**，要 1% 精度步长会非常小。
- 结论：**事件（不连续）后第一步用 BE 做“冲击步”，其余平滑段用 TR 拿二阶精度**。BE 步还会把 TR 需要的 i_C[k]/v_L[k] 历史量在拓扑变化后重新对齐（TR 的差分历史在断点处不能沿用）。

#### 5.2.3 方法状态机（next_method 的规则）

| 情形 | 方法 | 步长 |
|---|---|---|
| 冷启动 / 初始 DC 之后 | BE 1 步 | h_init |
| 任何事件（switch/diode 翻转、source 阶跳、PWL 折点、clock 沿）之后 | **BE 1 步（强制）** | h_restart=min(h/2, h_max_restart) |
| 上一步被拒（LTE 超限 / 非有限值） | BE | h ← h/4 |
| 连续 ≥2 个 BE 成功且无事件 | 切 TR | 按 LTE 长 |
| 检测到 TR 交替振铃（连续两步同态反号且幅值比 ≥0.5）| 插 2 步 BE | h ← h/2 |
| 平滑 TR 连续 3 步成功 | 保持 TR，允许 h×1.5 | ≤h_max |

TR 历史量的处理：每次 BE 步成功后，把 hist.i_C ← 当前 i_C、hist.v_L ← 当前 v_L 写入（“重置”）；TR 步只从已对齐的 hist 出发。

#### 5.2.4 步长自适应 / LTE

- TR 步的误差估计用**步长加倍**（step doubling）：一步 h 的解 x_h 与两步 h/2 的解 x_{h/2} 比较，err = |x_h−x_{h/2}|/(2^2−1)；tol = atol + rtol·max|x|（默认 rtol=1e−3，atol=1e−9）。
- h_new = h·clamp((tol/err)^(1/3), 0.2, 2.0)；h 永不超过 h_max，不低于 h_min。
- 还有“事件临近”保护：若 |g(t+h)| 接近 0（将要过零），把 h 减半先去找事件，不让一步跨过两个阈值。
- BE 步没有 LTE（一阶）→ 不放大 h，只做 1 步后恢复 TR。
- 预留 IntegrationMethod::TrBdf2（2阶 L-稳定，可选）：γ=2−√2。M1 先做 BE/TR 混合，TrBdf2 放后面。

### 5.3 一个组合例子：DCM 走到二极管关断点

```text
t0: D1 ON, i_L 递减 → 事件函数 i_f = i_d − G_off·v_ak 到达 0（ON→OFF 的 g 就是 i_f）
    在 [t,t+h] 用 secant 定位 τ；accept [t,τ]; apply_event → OFF; method=BE; h←h/2
    下一步 BE：电容/电感 companion 用新拓扑，hist 重置；求得 i_L 保持 0（D1 off，i=0 的约束不冲突）
    再下一步切 TR；若数值噪声让 i_L 变成 −1e−13 → 按 5.1.3 的 i_eps 判 0，保持 OFF → 不翻转
    若因 v_oc 又>Vf → 事件在步内定位 → 该是下一周期开管；不会在同点来回
```

### 5.4 M1 验收门（自动化数值测试）

> **v0.2 修订（含损耗口径）**：默认网表带 S1.Ron=0.05Ω、D1.Vf=0.3V、D1.Ron=0.02Ω，不能再用理想无损公式。下面的 G1/G2 全部改为**含 Vf 与 Ron 的伏秒/电荷平衡基准**；理想无损值只留作 sanity，不作门禁。

**统一基线**：Vin=12V, D=5/12, fsw=200kHz (Ts=5µs), L=47µH, C=220µF, 无 ESR, S1: Ron,S=0.05Ω, D1: Vf=0.3V, Ron,D=0.02Ω, Roff=1e8Ω；CCM: Rload=5Ω, **tEnd=15ms, hMax=1e−7**；DCM: Rload=50Ω, **tEnd=40ms, hMax=1e−7**（每周期 50 步）。**metrics（vout_avg / vout_ripple_pp / il_peak / il_valley / mode）只用最后 metricsWindowCycles=4 个完整开关周期的窗口统计**（tEnd 前的窗口；不足 4 个周期报 NUM-WINDOW-TOO-SHORT）。

| 门 | 工况 | 含损耗解析基准 | 判定 |
|---|---|---|---|
| G1 | CCM：Rload=5Ω | `R_eq = D·Ron,S + (1−D)·Ron,D = 0.0325Ω`；`Vout = [D·Vin − (1−D)·Vf] / [1 + R_eq/Rload] = 4.79384V`；`Iout=0.95877A`；`ΔIL = (Vin−Vout−Iout·Ron,S)·D·Ts/L = 0.31730A`；`IL_peak=1.11742A`, `IL_valley=0.80012A`；`vpp≈ΔIL/(8 f C)=0.9014mV` | 相对误差 <1%（ripple 5%）；`mode=="CCM"` |
| G2 | DCM：Rload=50Ω | 解 `Ipk=(Vin−v)/Ron,S·(1−e^{−Ron,S·D·Ts/L})`, `D2·Ts=(L/Ron,D)ln(1+Ipk·Ron,D/(v+Vf))`, 电荷平衡 `v/R=(1/T)(∫on i + ∫off i)` → `v=5.78683V`, `Ipk=0.27510A`, `D2=0.42465`, `Iout=0.11574A`, `vpp≈0.883mV` | 相对误差<1%；`mode=="DCM"` |
| G3 | 过零精度 | τ_event 与解析边界 `t=D2·Ts` 的误差 ≤ 1e−9 s（实测 1.90e−10 s） | 断言 |
| G4 | 无 toggling 死循环 | 每周期 diode 状态翻转 ==2（1 开 1 关）；NUM-DIODE-CHATTER 不出现；mode_pivots_max ≤ 8 | 断言 |
| G5 | 能量守恒 | Pin−Pout−loss < 1e−3 | 断言 |

**近理想 sanity（只作对照，不作门）**：把 Vf=0, Ron,S=Ron,D=0 时：CCM `Vout=D·Vin=5.000V`, `ΔIL=0.31028A`；DCM `K=2L/(R·Ts)=0.376`, `M=2/(1+√(1+4K/D²))=0.48679` → `5.8415V`, `D2=0.4393`。默认带损网表的 G1/G2 不能用这组值。

**tEnd 依据**：CCM 包络时间常数 ≈ R·C = 1.1ms（含电感约 1.25ms）⇒ 15ms≈12τ；DCM 的 RC=50Ω·220µF=11ms ⇒ 40ms≈3.6τ。1ms 都远未到稳态，旧 tEnd 作废。**所有均值/纹波/峰谷值只来自最后 4 个完整开关周期的 metricsWindowCycles=4 窗口。**

**验收测试文件**：crates/velopwl-core/tests/m1_buck_ccm.rs、m1_buck_dcm.rs、m1_event_zero_cross.rs、m1_diode_chatter.rs、m1_gate.rs（cargo xtask gate m1 跑全套并打印每项误差）。

### 5.5 与 SIMPLIS 840 的关系

本地 D:\SIMetrix840 装有 SIMPLIS 840，有 support\examples\SIMPLIS\... 的示例（.sxsch）。**只把它当黑盒对照**：同电路同参数跑一版取其 Vout_avg/纹波作 reference。绝不去逆向/解密它的加密模型文件；我们的解析器只吃未加密的纯文本子集（M3）。

---

## 6. 前端要点（M4 备忘，本轮不展开）

- 色板：#0B0D10 炭黑画布；通道1 #FACC15，2 #22D3EE，3 #F472B6，4 #34D399；全部数值 font-variant-numeric: tabular-nums + 等宽字体。
- React Flow 自定义矢量 SVG 器件 + 正交边 + 自动布局；仿真后节点悬浮 ProbeBubble（直流偏置/纹波）。
- uPlot：10 万+ 点、双光标 Δt/ΔV/1Δt、Bode 自动标注 fc/phase margin/gain margin。
- AI 审阅面板：参数变化 diff + 前后波形 overlay。

---

## 7. 确认后的 M0 → M1 落地顺序（建议）

1. **M0**：建 workspace 骨架 → velopwl-ir 模型 + schemars schema + validate.rs 的四类拓扑错误单测 → cargo xtask gate m0 绿。
2. **M1-a**：netlist.rs / mna.rs / integrate.rs / 器件 stamp（RLC、独立源、pwl switch）→ 线性 LC 测试。
3. **M1-b**：lcp.rs + event.rs + transient.rs 主循环 → CCM 先绿（无二极管动态）。
4. **M1-c**：二极管 → 过零插值 → DCM → 4 个 gate 测试全绿。
5. 最后产出 m1_report.md（每项误差数表）作为门禁证据。

— 本文的 3 个待你确认点：
  A. CircuitIR 的 $param 只支持 $name，v0.2 再上算术表达式？
  B. M1 的二极管默认模型用「Vf+Ron / Roff」还是纯理想（Vf=0,Ron=0）由 LCP 处理？我默认前者。
  C. M1 是否就要把 PwlSwitch 的 clock 控制（做开环 Buck 的开关）纳入？我默认要（没有它无法做 12V→5V 开环测试）。


### 5.4.1 M1 实现结果（2026-12-29，cargo xtask gate m1 PASS）

- CCM: vout_avg=4.793843V (err 0.0001%), vout_ripple_pp=0.0009017V, il_peak=1.117409A, il_valley=0.800095A; steps=162297, max_mode_pivots=2, diode_toggles=6000=2/cycle。
- DCM: vout_avg=5.787094V (err 0.0046%), il_peak=0.275105A; steps=448501, max_mode_pivots=2, diode_toggles=16000=2/cycle。
- G3 实测 zero-cross err=1.90e−10 s；G5 已修 te+ 采样后：CCM Pin=4.79406W Pout=4.59619W loss=0.19788W（理论导通损耗约 0.1979W 对齐）；DCM Pin=0.68803W Pout=0.66981W loss=0.01822W。（修前 CCM Pin 4.80358/loss 0.20740；DCM Pin 0.69628/loss 0.02647）
- 实现遵循 4 条工程细节：tau+ LCP 用 h_restart 的 BE companion；clock 整数边沿 + 显式对齐；有向阈值 v_ak−Vf>+v_eps / i_f<−i_eps；BE→TR 后按实际积分公式回算 i_C/v_L；hMax=1e−7 且 gate 在 release 下运行，MAX_STEPS=4·ceil(tEnd/hMax)+20000。

- 回归：m1_hardening_regression 两个测试通过（非零 Capacitor.ic 稳态起跑 25µs；t_end=12.345µs 精确截断到 1e−15 内）。
