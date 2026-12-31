# VeloPWL 内置 Agent Harness 调研与决策报告

**2026-12-31 · 评审对象为本地 c11236a 加分区预览改动 · 仅调研，未修改运行代码**

## 结论

建议保留 Rust 编排循环、React 画布和现有 CircuitIR。下一步优先实现「在副本试改，独立验收，按版本提交」。第一个交付场景选闭环 Buck 的 VAC1/BP1 重排与分区。它能同时检验工具状态、画布隔离、布线正确性和撤销，而且无需先解决所有拓扑的自动综合。

本次通过 ego 查阅官方资料与公开源码。另在本机启动隔离的 VeloPWL release 服务和模拟模型端点，走真实 SSE、工具执行、PTC 与画布回读。模拟模型按预设顺序返回工具调用，因此下列实验测的是编排行为，不评价模型能力。未调用外部模型，未使用用户工程库，未运行外部仓库代码或 Cadence 仿真。外部项目没有做同条件性能排名。

## 1. 三个已复现问题

测试使用独立端口、临时工程路径和临时鉴权，依次请求 `POST /api/agent/pi/stream`，以 `get_schematic` 回读服务端画布。记录模型下一轮收到的工具内容、前端收到的 `tool_execution_end` 和实际画布。前端判断来自代码复核，未在浏览器重放这三条模拟流。

| 输入 | 实测事实 | 修复后验收标准 |
| --- | --- | --- |
| `run_ptc` 执行 `return 42;` | 工具内容为 `ok=true, error=null, result=42`，SSE 却为 `ok=false`，同时显示「PTC 完成」 | 模型、事件、面板对执行结果一致。不存在工程验收项时显示「未要求验收」 |
| `set_schematic` 仅含 R1，10 Ω，连接 a、b，地悬空，无分析项 | 返回 `ok=true, valid=false`，SSE 为成功，摘要为「拓扑校验存在错误」。服务端画布从 3 个元件变成 1 个 | 允许保留未完成草稿，但原图版本和元件保持不变。显示「草稿校验失败」，不能标记为已交付 |
| 在同一 PTC 脚本执行 `velopwl.newSchematic('buck_ol','partial')` 后主动抛错 | PTC 报错，回读画布仍为 partial，含 6 个元件 | 原图与历史不变，错误关联到具体调用，失败候选可供诊断，不能自动覆盖原图 |

**故障链。** [PTC 成功分支](../crates/velopwl-server/src/ptc.rs#L421) 返回空错误。服务端 [run_ptc](../crates/velopwl-server/src/lib.rs#L1121) 将它序列化为 null，[事件判断](../crates/velopwl-server/src/pi_harness.rs#L980) 却要求键不存在。[面板](../web/src/components/AgentPanel.tsx#L601) 据此显示状态。另一方向，[set_schematic](../crates/velopwl-server/src/lib.rs#L1079) 在取得诊断后仍写入并广播。脚本的[内部工具](../crates/velopwl-server/src/ptc.rs#L156)也直接操作同一份状态。只改红绿图标无法阻止半成品进入画布。

## 2. 现有基础与待验证风险

| 现有机制 | 缺口与建议 |
| --- | --- |
| [Rust 多轮 SSE](../crates/velopwl-server/src/pi_harness.rs#L657)，默认 24 轮，上限 32 轮，已有模拟服务测试 | 本地实现借鉴 Pi 事件模型。保留接口，在工具前、工具后和回合结束增加可测试的检查点 |
| [面板](../web/src/components/AgentPanel.tsx#L514)取末 8 条消息，服务端至多接收 10 条历史。单次工具内容超过 14,000 字符后直接截断 | 可能截断 JSON 和末尾诊断。保存完整结果并给模型有效的摘要 JSON、结果引用、分页查询和剩余预算。恢复时以工程快照与测量记录为准 |
| [共享画布](../crates/velopwl-server/src/lib.rs#L39)及 [Web 同步](../web/src/App.tsx#L514) | 单个服务共享一个当前画布。分区更新有名称和元件比对，但同名副本仍可能混淆。按文档实例、画布版本和任务隔离。此项为静态风险，未复现跨标签覆盖 |
| [工程保存版本检查](../crates/velopwl-server/src/projects.rs#L299)已支持 expectedVersion | 将同样的冲突语义扩展到未保存画布。工程库版本和画布修订号分开，前者不能发现两次保存之间的编辑 |
| 前端 AbortController、SSE 发送失败退出、[部分仿真请求的取消令牌](../crates/velopwl-server/src/lib.rs#L75) | [Agent 工具](../crates/velopwl-server/src/lib.rs#L1006)经 spawn_blocking 执行。未见贯穿 PTC、求解器和最终写入的同一取消令牌。需做运行中取消测试，不能仅凭前端停止显示断言计算停止 |
| [几何检查](../web/src/lib/schematicLint.ts#L71)、[分区计算](../web/src/lib/regions.ts)和 set_regions 已有 | AI 获得的成员校验结果无法证明框实际可见。几何、隐藏原因、端点和布局版本要从渲染端回传。无界面运行时应标明未进行渲染核验 |

## 3. 五个通用 Harness 的可借鉴机制

| 项目与一手资料 | 核实到的机制 | 对 VeloPWL 的具体启发 |
| --- | --- | --- |
| [Codex App Server 文档](https://developers.openai.com/codex/app-server/) · [请求分发源码](https://github.com/openai/codex/blob/cfbdbdcc4a6308425c91e70d30fca332f1bdd530/codex-rs/app-server/src/message_processor.rs) | thread、turn、item 分层。执行中可 steer 或 interrupt。文档明确 thread/revert 不改变本地文件 | 区分「追加约束」「取消任务」「恢复电路」。追加约束改变验收标准时使旧评估失效 |
| [Claude Code 检查点](https://code.claude.com/docs/en/checkpointing) · [Hooks](https://code.claude.com/docs/en/hooks) | 可分别恢复代码与对话，工具执行前可拦截，成功和失败有不同事件。仅由 Bash 改动的文件存在覆盖范围限制 | 统一收口直接工具、PTC、MCP 三条写入路径。外部导出单独记录，不能承诺撤销已写出的文件。本项依据公开文档 |
| [Pi 主循环](https://github.com/badlogic/pi-mono/blob/58ac65df2476a35430267a9d0c77fb9f9cb9a5a4/packages/agent/src/agent-loop.ts) · [接口说明](https://github.com/badlogic/pi-mono/tree/58ac65df2476a35430267a9d0c77fb9f9cb9a5a4/packages/agent) | beforeToolCall、afterToolCall、finishTurn、用户纠偏队列及 AbortSignal | 写入前校验版本，执行后检查结果，回合结束核对未满足指标。写任务按文档串行，独立只读测量可并发 |
| [OpenCode API](https://opencode.ai/docs/build/api) · [revert.ts](https://github.com/anomalyco/opencode/blob/7daf7e7199f6a716636d9d0b8df023229cc12de8/packages/core/src/session/revert.ts) | stage、clear、commit 区分回退步骤。源码显示 stage 就可能恢复文件，并记录快照和差异 | 借鉴可查看、可取消的差异交互。VeloPWL 的预览放在独立候选图，避免在原图上先改再恢复 |
| [OpenHands 持久化](https://docs.openhands.dev/sdk/guides/convo-persistence) · [状态源码](https://github.com/OpenHands/software-agent-sdk/blob/de083aaac0ffa744f25bca5ff09adcd10b892a57/openhands-sdk/openhands/sdk/conversation/state.py) | 以会话 ID 组织事件、执行状态和工具输出，恢复时检查工具配置 | 持久化任务版本、已验证步骤和结果索引。恢复前确认工具版本与候选图一致，禁止盲目重放有副作用的调用 |

## 4. Arcadia-1 专项

这组项目最值得借鉴的是把工程知识、确定性工具和独立判据分开。建议按以下顺序阅读。

### 优先采用的四种设计

1. **[analog-agents](https://github.com/Arcadia-1/analog-agents/tree/644293059dd3aef248e89b1bd358be76510b7898) 的职责划分。** [pipeline](https://github.com/Arcadia-1/analog-agents/blob/644293059dd3aef248e89b1bd358be76510b7898/skills/analog-pipeline/SKILL.md)把规格、测试台、设计和验收分开，明确区分仅审查和仿真验证。仓库说明中每个子块最多三轮设计验证，再升级到拓扑或预算调整。VeloPWL 可先用单个模型配合只读验证器，禁止调参工具改测试条件。三轮可作为初始预算，不能视为普适最优值。
2. **[ams-skills 的同步 Buck](https://github.com/Arcadia-1/ams-skills/blob/66628b202c025cfd344261314414d48e1db68e90/skills/dcdc-buck/SKILL.md) 的测量约定。** [分析脚本](https://github.com/Arcadia-1/ams-skills/blob/66628b202c025cfd344261314414d48e1db68e90/skills/dcdc-buck/assets/tb/analyze_buck.py)按频率和周期数取末段窗口，计算输出纹波峰峰值等。脚本包含独立行为模型，跑通示例不能证明用户电路达标。VeloPWL 还需检查是否已稳态、窗口是否足够、取样是否覆盖极值。COT 变频场景按实际开关沿切周期。Spectre 的分析建议不能直接替代 VeloPWL 的 POP 与周期小信号分析。
3. **[virtuoso-bridge-lite 精确几何](https://github.com/Arcadia-1/virtuoso-bridge-lite/blob/69ec56ff04749d8765db6c247df5e86db85a871f/src/virtuoso_bridge/virtuoso/schematic/exact_geometry.py)和[检查保存结果](https://github.com/Arcadia-1/virtuoso-bridge-lite/blob/69ec56ff04749d8765db6c247df5e86db85a871f/src/virtuoso_bridge/virtuoso/schematic/diagnostics.py)。** 根据真实引脚偏移建立水平、竖直等式约束，端点可引用端子、端口和节点。检查状态、保存状态、错误、告警、日志可用性分别记录。适合解决「图上贴近但没有接到正确 pin」和「已写入却未验收」。
4. **[analog-design-bench](https://github.com/Arcadia-1/analog-design-bench/tree/44cf8dc451f0dceb7f2691835cebd650b5de74ef) 的独立评分。** v2.1 说明列出 50 个任务并区分候选环境和验证环境。[示例评分脚本](https://github.com/Arcadia-1/analog-design-bench/blob/44cf8dc451f0dceb7f2691835cebd650b5de74ef/benchmarks/v2.1/rlc-broadband-50-to-200-match-v3/tests/test.sh)对预算耗尽等情况保留失败结果。[示例任务仓库](https://github.com/Arcadia-1/analog-design-bench-examples)可参考目录结构。产品里应分开显示「设计不达标」「未测」「执行超时」，不要把三者混为同一个分数。

### 只借鉴部分机制

- [AMS-IO-Agent 生成器](https://github.com/Arcadia-1/AMS-IO-Agent/blob/cfc7cc49aa1e165d6d9dbf506503b3baa03a67d8/src/tools/io_ring_generator_tool.py)从结构化配置转向专用生成器。[AMS-IO-Bench](https://github.com/Arcadia-1/AMS-IO-Bench)定义 60 个 IO 环任务、五级联合通过标准，并区分首次和多次尝试。可迁移的是约束输入与逐关验收方法。芯片 IO 环的 DRC/LVS 不适合作为电源原理图的直接评分标准。
- [gmoverid-skill](https://github.com/Arcadia-1/gmoverid-skill)展示表征数据与查表 API 配套。可用于器件模型和损耗数据，查表必须标明有效范围。
- [netlist-crawler](https://github.com/Arcadia-1/netlist-crawler)在作者仓库列表中标为归档。可参考图查询和紧凑摘要，优先复用 CircuitIR。[behavioral-veriloga-eval](https://github.com/Arcadia-1/behavioral-veriloga-eval)区分预检查与正式评测证据，适合报告分级。
- **一个不能照搬的细节。** [post_sim_check.py](https://github.com/Arcadia-1/analog-agents/blob/644293059dd3aef248e89b1bd358be76510b7898/hooks/post_sim_check.py)会把缺失信号标为失败，但所读版本的 `check_spec` 使用 `if min / elif max`。同时提供上下限时该分支只比较下限。VeloPWL 要独立检查两端，并拒绝无单位、非有限值或未定义比较规则的验收结果。

## 5. 建议的最小实现

### 运行与提交

1. **固定基线。** 开始时记录文档实例 ID、画布修订号、任务 ID、规格版本和候选快照。明确任务是仅排版、允许改电路，还是只读分析。未保存图也分配独立实例 ID。
2. **在候选图执行。** 直接工具和 PTC 子调用共用任务副本。多步失败时整体丢弃或留作诊断。批量操作只生成一个撤销项。MCP 明确指定目标文档，目标不唯一时拒绝猜测。
3. **独立检查。** 只读检查器接收冻结的候选和规格。布局任务对比器件、引脚到网络映射、参数、控制表达式、探针引用与分析配置。仅允许白名单中的布局字段改变。前端回传与候选版本一致的真实几何、隐藏分区及原因。
4. **提交前再次核对版本。** 用户同时移动元件、切换工程或修改规格时保留原图，提供差异和重新计算入口。禁止在取消之后提交迟到结果。前端断流、主动取消和后台继续运行应有不同状态。
5. **重启后恢复。** 保存事件序号、输入摘要、候选版本、工具版本、测量证据引用、最后完成步骤与提交标识。重新连接后先查询提交结果。无法确认是否已执行的写入应显示待核对，不能再执行一次碰运气。

### 给面板和模型同一份结果

| 维度 | 推荐取值 | 面板含义 |
| --- | --- | --- |
| 工具执行 | 成功、失败、取消、超时 | 本次调用有没有完成 |
| 电路检查 | 通过、失败、未执行 | 引脚、拓扑和模型是否满足当前检查 |
| 仿真 | 收敛、不收敛、未运行、结果过期 | 能否对这份电路解释测量结果 |
| 规格 | 通过、未达标、证据不足、不适用 | 所有必测项是否有可信数据且符合要求 |
| 画布 | 草稿、待确认、已提交、版本冲突、已撤销 | 用户原图到底有没有变化 |

每个数字附带电路版本、模型与求解器版本、工况、单位、测量窗、阈值、比较方式和原始结果引用。仅排版时，无需强制仿真。电路或模型变化后使旧的电气结论失效。布局变更只使旧的几何结论失效。用户未给容差时不能擅自把标称值解释为某个合格区间。

### 第一条端到端验收用例

**指令示例**　保持电路不变，整理闭环 Buck 的环路套件，给功率级、反馈控制、环路测量分区，在功率级内嵌套输出滤波。

- 基准图固定为插入套件后的闭环样例。要求 VAC1.p → vfb_inj、VAC1.n → vout、BP1.num → vout、BP1.den → vfb_inj，且其他端子映射不变。比较网表后再看截图。
- 默认重排后，规定该样例的 VAC1、BP1 同列，A 端采样线最多一个折点，B 端接到同一高度的三通。反馈干线只绘制一次。对自定义布局不套用该样例的折点上限。
- 四个框都必须可见，子区连同标题完整落入父区，其他框保持分离。任一框因冲突隐藏即为该任务未完成。分别在 960×908 和 1680×1050、明暗主题检查标题和端点。缩放后仍能点到引脚。
- 故意插入工具异常、取消、并发手动编辑、断流重连。任何一种路径都不得静默覆盖用户原图或重复提交。成功后一次撤销恢复原图。
- 用 ego 做交互复核，使用结构化几何断言做回归。缺少渲染端时只报告已完成的结构检查。

## 6. 实施顺序与评测

| 顺序 | 建议交付 | 可否进入下一步的判断 |
| --- | --- | --- |
| P0-A | 统一工具状态、加入三条模拟流回归 | 执行状态与诊断无矛盾，空错误值处理正确 |
| P0-B | 文档隔离、候选副本、取消和版本提交 | 失败脚本、取消与旧版本提交均不改动原图，跨标签隔离可复现 |
| P1-A | inspect_schematic、lint_schematic、分区回读、候选差异预览 | 闭环 Buck 全流程通过，能说明每个被隐藏分区的原因 |
| P1-B | Buck 专用规格、测量脚本和验收记录 | 故意设置缺失信号、不收敛、上限越界、过期波形，均不得报达标 |
| P2 | 持久化恢复、更多拓扑、按需加载 Skill | 重启后能从已确认步骤继续，评测分开报告首次成功率和预算内成功率 |

**最小评测集建议。** 先建 12 个固定任务，覆盖 3 个已复现问题、2 个交互冲突（中途取消、并发修改）、3 个画布任务（环路套件、嵌套冲突、新器件接线）、4 个测量任务（正常、缺信号、超上限、旧结果）。外加跨标签和重启故障注入。报告逐项列出首次通过、限定尝试内通过、误报成功、非预期写入、耗时和模型调用成本。任何一次非预期写入或虚报达标均阻止发布。此处是建议的门槛，未声称已经跑完这些评测。

**暂缓投入。** 暂不引入多 Agent 调度、跨项目长期记忆或通用视觉评分。先用同一组任务比较「当前循环」与「候选副本 + 独立验收」的差异。只有在错误能稳定归因于角色冲突、上下文不足或几何检查盲区时，再增加相应复杂度。
