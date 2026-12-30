import { useState } from "react";
import { Bot, Check, Copy, Plug, Send, Settings, Sparkles, X } from "lucide-react";
import { apiCanvasTool } from "../api";
import type { CircuitIR, StabilityReport } from "../types";

interface AgentPanelProps {
  circuit: CircuitIR | null;
  stability: StabilityReport | null;
  onClose: () => void;
}

interface ChatMessage {
  id: string;
  role: "user" | "assistant";
  text: string;
  actions?: string[];
}

interface LlmConfig {
  baseUrl: string;
  model: string;
  apiKey: string;
}

const LLM_STORAGE_KEY = "velopwl.agent.llm";

function loadLlmConfig(): LlmConfig {
  try {
    const raw = localStorage.getItem(LLM_STORAGE_KEY);
    if (raw) {
      const p = JSON.parse(raw);
      return {
        baseUrl: typeof p.baseUrl === "string" ? p.baseUrl : "https://api.openai.com/v1",
        model: typeof p.model === "string" ? p.model : "gpt-4o-mini",
        apiKey: typeof p.apiKey === "string" ? p.apiKey : "",
      };
    }
  } catch {
    // ignore
  }
  return {
    baseUrl: "https://api.openai.com/v1",
    model: "gpt-4o-mini",
    apiKey: "",
  };
}

const MCP_SNIPPET = `{
  "mcpServers": {
    "velopwl": {
      "command": "D:\\\\funproject\\\\VeloPWL\\\\target\\\\release\\\\velopwl-mcp.exe",
      "args": [],
      "env": {
        "VELOPWL_SERVER_URL": "http://127.0.0.1:3001"
      }
    }
  }
}`;

/** OpenAI function-calling tool definitions backed directly by live /api/canvas/tool -> WS broadcast */
const LIVE_TOOLS = [
  {
    type: "function",
    function: {
      name: "get_schematic",
      description: "Read the current live workbench schematic CircuitIR JSON and topology diagnostics.",
      parameters: { type: "object", properties: {} },
    },
  },
  {
    type: "function",
    function: {
      name: "new_schematic",
      description: "Create a new blank, buck_ol, or boost_ol schematic on the live canvas.",
      parameters: {
        type: "object",
        properties: {
          template: { type: "string", enum: ["blank", "buck_ol", "boost_ol"] },
          name: { type: "string" },
        },
      },
    },
  },
  {
    type: "function",
    function: {
      name: "add_element",
      description:
        "Add any power, port/net_label, control, or digital logic gate element (resistor, capacitor, inductor, transformer, diode, pwl_switch, vsource, isource, vcvs, vccs, net_label, compensator, comparator, sawtooth, summer, gain, integrator, limiter, and, or, nand, nor, xor, not, sr_latch, deadtime) directly onto the live canvas.",
      parameters: {
        type: "object",
        properties: { element: { type: "object" } },
        required: ["element"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "transform_element",
      description:
        "Set CAD layout geometry on an element (or subcircuit group): x/y canvas coordinates, rot (0/90/180/270 degrees), flipX, flipY.",
      parameters: {
        type: "object",
        properties: {
          id: { type: "string" },
          x: { type: "number" },
          y: { type: "number" },
          rot: { type: "number" },
          flipX: { type: "boolean" },
          flipY: { type: "boolean" },
        },
        required: ["id"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "manage_subcircuit",
      description:
        "Package elements into a hierarchical collapsible Subcircuit macro block (action: group, collapse, expand, ungroup).",
      parameters: {
        type: "object",
        properties: {
          action: { type: "string", enum: ["group", "collapse", "expand", "ungroup"] },
          group_id: { type: "string" },
          name: { type: "string" },
          members: { type: "array", items: { type: "string" } },
          collapsed: { type: "boolean" },
        },
        required: ["action"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "update_element",
      description: "Patch an existing element's parameters, pins, new_id, ESR/ESL/DCR, weights, waveform, or control mode.",
      parameters: {
        type: "object",
        properties: {
          id: { type: "string" },
          patch: { type: "object" },
        },
        required: ["id", "patch"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "remove_element",
      description: "Remove an element by ID from the live schematic.",
      parameters: {
        type: "object",
        properties: { id: { type: "string" } },
        required: ["id"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "connect_pins",
      description: "Wire two element pins onto a shared net/signal, or tie a single pin to gnd/net.",
      parameters: {
        type: "object",
        properties: {
          src_id: { type: "string" },
          src_pin: { type: "string" },
          dst_id: { type: "string" },
          dst_pin: { type: "string" },
          net: { type: "string" },
        },
        required: ["src_id", "src_pin"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "add_port",
      description: "Add an input port to a multi-port element (summer with weight, and/or/nand/nor/xor) or add a waveform probe (element_id='probe', net='v(sw)').",
      parameters: {
        type: "object",
        properties: {
          element_id: { type: "string" },
          net: { type: "string" },
          weight: { type: "number" },
        },
        required: ["element_id", "net"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "set_parameter",
      description: "Set or create a $Param value on the live schematic and re-run live simulation.",
      parameters: {
        type: "object",
        properties: {
          param: { type: "string" },
          value: { type: "number" },
        },
        required: ["param", "value"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "run_simulation",
      description: "Run POP, AC Bode, transient, and stability analysis on the live schematic and push results to the UI.",
      parameters: {
        type: "object",
        properties: {
          mode: { type: "string", enum: ["all", "pop", "ac", "transient", "stability"] },
        },
      },
    },
  },
  {
    type: "function",
    function: {
      name: "analyze_stability",
      description: "Inspect Floquet eigenvalues, damping ratio zeta, subharmonic risk, per-cycle multi-toggle, and AC margins.",
      parameters: { type: "object", properties: {} },
    },
  },
  {
    type: "function",
    function: {
      name: "run_monte_carlo",
      description: "Run parallel Monte Carlo tolerance & worst-case corner yield analysis across parameter tolerances.",
      parameters: {
        type: "object",
        properties: {
          tolerances: {
            type: "array",
            items: {
              type: "object",
              properties: {
                param: { type: "string" },
                tolerancePct: { type: "number" },
                distribution: { type: "string", enum: ["gaussian", "uniform"] },
              },
              required: ["param", "tolerancePct"],
            },
          },
          samples: { type: "integer" },
          includeStability: { type: "boolean" },
        },
        required: ["tolerances"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "design_compensator",
      description:
        "Synthesize a Type I/II/III compensator via K-Factor (target_fc_hz, target_pm_deg) or manual poles/zeros (f_ugf, f_z1, f_p1, f_z2, f_p2), returning op-amp RC BOM (R1..R3, C1..C3) and optionally applying live to the schematic.",
      parameters: {
        type: "object",
        properties: {
          comp_type: { type: "string", enum: ["type1", "type2", "type3"] },
          target_fc_hz: { type: "number" },
          target_pm_deg: { type: "number" },
          f_ugf: { type: "number" },
          f_z1: { type: "number" },
          f_p1: { type: "number" },
          f_z2: { type: "number" },
          f_p2: { type: "number" },
          r1_ohm: { type: "number" },
          apply: { type: "boolean" },
        },
      },
    },
  },
  {
    type: "function",
    function: {
      name: "run_fft_spectrum",
      description:
        "Compute Hann-windowed Radix-2 FFT spectrum of a POP steady-state signal (vout, il, iin, or probe), returning DC, fundamental f1, THD %, and subharmonic f1/2 dBc.",
      parameters: {
        type: "object",
        properties: {
          signal: { type: "string" },
          cycles: { type: "integer" },
          n_bins: { type: "integer" },
        },
      },
    },
  },
  {
    type: "function",
    function: {
      name: "measure_waveform",
      description:
        "Measure min, max, pk-pk, avg, RMS, and optional A/B dual-cursor readout (t_a, t_b -> dt, freq_hz, dv) on any waveform signal.",
      parameters: {
        type: "object",
        properties: {
          signal: { type: "string" },
          cycles: { type: "integer" },
          t_a: { type: "number" },
          t_b: { type: "number" },
        },
      },
    },
  },
  {
    type: "function",
    function: {
      name: "optimize_design",
      description:
        "Parallel multi-parameter design optimizer (coordinate search over parameters or element fields like COMP1.f_ugf, L, C) targeting vout, max_ripple_v, min_phase_margin_deg, min_efficiency_pct, optionally applying to live canvas.",
      parameters: {
        type: "object",
        properties: {
          params: {
            type: "array",
            items: {
              type: "object",
              properties: {
                name: { type: "string" },
                min: { type: "number" },
                max: { type: "number" },
                log_scale: { type: "boolean" },
              },
              required: ["name", "min", "max"],
            },
          },
          target_vout: { type: "number" },
          max_ripple_v: { type: "number" },
          min_phase_margin_deg: { type: "number" },
          min_efficiency_pct: { type: "number" },
          max_iterations: { type: "integer" },
          apply: { type: "boolean" },
        },
        required: ["params"],
      },
    },
  },
  {
    type: "function",
    function: {
      name: "run_step_response",
      description:
        "Run a zero-startup POP-seeded Load Step or Line Step large-signal transient verification, measuring undershoot (V/%), overshoot (V/%), settling time (s), recovery excursion, and peak inductor current.",
      parameters: {
        type: "object",
        properties: {
          step_kind: { type: "string", enum: ["load", "line"] },
          step_delta: { type: "number" },
          pre_time_s: { type: "number" },
          pulse_width_s: { type: "number" },
          post_time_s: { type: "number" },
          edge_time_s: { type: "number" },
          settle_band_pct: { type: "number" },
        },
      },
    },
  },
];

const SYSTEM_PROMPT = `You are the live EDA Agent inside VeloPWL (a PWL power electronics simulator).
You have 100% parity with every human workbench tool: read/draw/wire schematics, design Type I/II/III compensators with op-amp RC BOMs, run POP/transient/AC/FFT/waveform measurements/Monte Carlo/stability audits, and run parallel multi-parameter design optimization directly on the live canvas.
Always respond concisely in Chinese.
When asked to build, compensate, or optimize a circuit, call the live canvas tools step by step so the user watches the schematic and waveforms update in real time.
Supported element kinds: resistor, capacitor (esr, esl), inductor (dcr, i_sat, l_sat), transformer (p1/n1/p2/n2, n_ratio, lm, lk, dcr), diode, pwl_switch (t_rise, t_fall, c_oss), vsource, isource, vcvs, vccs, compensator (type1/type2/type3, vref, vfb, out, f_ugf, f_z1, f_p1, f_z2, f_p2, r1_ref), sawtooth, summer, gain, integrator, limiter, comparator, and, or, nand, nor, xor, not, sr_latch, deadtime (in, out_hi, out_lo, t_dead).`;

export function AgentPanel({ circuit, stability, onClose }: AgentPanelProps) {
  const [tab, setTab] = useState<"chat" | "config">("chat");
  const [cfg, setCfg] = useState<LlmConfig>(loadLlmConfig);
  const [copiedMcp, setCopiedMcp] = useState(false);

  const [messages, setMessages] = useState<ChatMessage[]>([]);
  const [input, setInput] = useState("");
  const [running, setRunning] = useState(false);
  const [liveStatus, setLiveStatus] = useState<string | null>(null);

  const isLocalOllama = /localhost|127\.0\.0\.1/.test(cfg.baseUrl);
  const isConfigured = Boolean(cfg.baseUrl.trim() && cfg.model.trim() && (cfg.apiKey.trim() || isLocalOllama));

  const saveCfg = (next: LlmConfig) => {
    setCfg(next);
    try {
      localStorage.setItem(LLM_STORAGE_KEY, JSON.stringify(next));
    } catch {
      // ignore
    }
  };

  const handleSend = async (raw?: string) => {
    const text = (raw ?? input).trim();
    if (!text || running || !isConfigured) return;
    if (!raw) setInput("");

    const userMsg: ChatMessage = { id: `u-${Date.now()}`, role: "user", text };
    setMessages((prev) => [...prev, userMsg]);
    setRunning(true);
    setLiveStatus("思考中…");

    const actionLog: string[] = [];
    const contextSummary = circuit
      ? `Current schematic "${circuit.meta?.name ?? "untitled"}": ${circuit.elements.length} elements, nodes=[${circuit.nodes.join(", ")}], params=${JSON.stringify(circuit.parameters)}. Latest stability=${stability ? `${stability.overall_health}, |λ|max=${stability.max_floquet_mag.toFixed(4)}, ζ=${stability.dominant_damping_ratio?.toFixed(3) ?? "n/a"}, subharmonic=${stability.subharmonic_risk}, multi_toggle=${stability.cycle_events.multi_toggle_detected}` : "not run yet"}.`
      : "No schematic loaded yet.";

    const apiMessages: any[] = [
      { role: "system", content: `${SYSTEM_PROMPT}\n\n${contextSummary}` },
      ...messages.slice(-8).map((m) => ({ role: m.role, content: m.text })),
      { role: "user", content: text },
    ];

    try {
      const endpoint = `${cfg.baseUrl.replace(/\/+$/, "")}/chat/completions`;
      const headers: Record<string, string> = { "Content-Type": "application/json" };
      if (cfg.apiKey.trim()) headers.Authorization = `Bearer ${cfg.apiKey.trim()}`;

      let finalText = "";
      for (let round = 0; round < 8; round++) {
        const resp = await fetch(endpoint, {
          method: "POST",
          headers,
          body: JSON.stringify({
            model: cfg.model.trim(),
            messages: apiMessages,
            tools: LIVE_TOOLS,
            tool_choice: "auto",
            temperature: 0.2,
          }),
        });
        if (!resp.ok) {
          throw new Error(`LLM HTTP ${resp.status}: ${(await resp.text()).slice(0, 220)}`);
        }
        const data = await resp.json();
        const choiceMsg = data?.choices?.[0]?.message;
        if (!choiceMsg) throw new Error("LLM 返回格式异常（无 message）");

        const toolCalls = choiceMsg.tool_calls;
        if (Array.isArray(toolCalls) && toolCalls.length > 0) {
          apiMessages.push(choiceMsg);
          for (const tc of toolCalls) {
            const fnName: string = tc?.function?.name ?? "";
            let fnArgs: Record<string, any> = {};
            try {
              fnArgs = tc?.function?.arguments ? JSON.parse(tc.function.arguments) : {};
            } catch {
              fnArgs = {};
            }
            setLiveStatus(`正在执行 ${fnName}…`);
            actionLog.push(fnName);
            let toolRes: any;
            try {
              toolRes = await apiCanvasTool(fnName, fnArgs);
            } catch (e: any) {
              toolRes = { error: String(e?.message ?? e) };
            }
            apiMessages.push({
              role: "tool",
              tool_call_id: tc.id,
              content: JSON.stringify(toolRes),
            });
          }
          continue;
        }

        finalText = choiceMsg.content || "已完成画布操作。";
        break;
      }

      setMessages((prev) => [
        ...prev,
        {
          id: `a-${Date.now()}`,
          role: "assistant",
          text: finalText || "已执行完最大步数工具调用。",
          actions: actionLog.length > 0 ? actionLog : undefined,
        },
      ]);
    } catch (e: any) {
      setMessages((prev) => [
        ...prev,
        {
          id: `e-${Date.now()}`,
          role: "assistant",
          text: `请求失败：${String(e?.message ?? e)}`,
          actions: actionLog.length > 0 ? actionLog : undefined,
        },
      ]);
    } finally {
      setRunning(false);
      setLiveStatus(null);
    }
  };

  const handleCopyMcp = () => {
    void navigator.clipboard?.writeText(MCP_SNIPPET);
    setCopiedMcp(true);
    setTimeout(() => setCopiedMcp(false), 1800);
  };

  return (
    <aside className="inspector" aria-label="Agent 实时协同">
      <div className="inspector-head">
        <div className="seg seg-sm">
          <button
            type="button"
            className={tab === "chat" ? "active" : ""}
            onClick={() => setTab("chat")}
          >
            <Sparkles size={12} /> 对话
          </button>
          <button
            type="button"
            className={tab === "config" ? "active" : ""}
            onClick={() => setTab("config")}
          >
            <Settings size={12} /> 模型 & MCP
          </button>
        </div>

        <button type="button" className="icon-btn" onClick={onClose} title="返回属性面板" aria-label="返回属性面板">
          <X size={14} />
        </button>
      </div>

      {tab === "chat" ? (
        <div className="agent-chat">
          {!isConfigured ? (
            <div className="agent-setup-card">
              <div className="row" style={{ justifyContent: "flex-start", gap: 6 }}>
                <Bot size={16} className="c2" />
                <strong>连接真实大模型或外部 MCP</strong>
              </div>
              <p className="muted" style={{ margin: "6px 0 10px", lineHeight: 1.5 }}>
                Agent 通过标准 Tool Calling 直接操作当前画布（放置器件、加逻辑门与端口、连线、运行仿真与稳定性分析），实时同步到原理图与波形。
              </p>
              <div className="btn-group" style={{ flexWrap: "wrap", marginBottom: 8 }}>
                <button
                  type="button"
                  className="btn btn-xs primary"
                  onClick={() => setTab("config")}
                >
                  <Settings size={11} /> 配置模型 API / Ollama
                </button>
                <button
                  type="button"
                  className="btn btn-xs"
                  onClick={() => {
                    handleCopyMcp();
                    setTab("config");
                  }}
                >
                  <Plug size={11} /> 复制 MCP 实时接入配置
                </button>
              </div>
              <div className="muted" style={{ fontSize: 10.5 }}>
                外部客户端（Claude Code / Cursor / Codex / Antigravity）连接 MCP 后，同样可直接在此画布实时绘电路与跑仿真。
              </div>
            </div>
          ) : (
            <>
              <div className="agent-msgs">
                {messages.length === 0 && (
                  <div className="muted pad-sm" style={{ lineHeight: 1.6 }}>
                    已连接 <strong>{cfg.model}</strong>。可直接指令绘制或修改当前电路，例如：
                    <div className="agent-prompts">
                      {[
                        "给当前电路增加一个 SR 锁存器与比较器保护逻辑并仿真",
                        "新建一个 24V 转 12V Buck，加 ESR 阻尼并运行稳定性分析",
                        "给当前加减器新增一个前馈端口并观察波特图变化",
                      ].map((q) => (
                        <button
                          key={q}
                          type="button"
                          className="agent-prompt-btn"
                          onClick={() => void handleSend(q)}
                        >
                          {q}
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                {messages.map((m) => (
                  <div key={m.id} className={`agent-msg ${m.role}`}>
                    {m.actions && (
                      <div className="agent-actions muted numeric">
                        执行：{m.actions.join(" → ")}
                      </div>
                    )}
                    <div>{m.text}</div>
                  </div>
                ))}

                {liveStatus && <div className="muted pad-sm">{liveStatus}</div>}
              </div>

              <form
                className="agent-input-row"
                onSubmit={(e) => {
                  e.preventDefault();
                  void handleSend();
                }}
              >
                <input
                  type="text"
                  className="input"
                  style={{ flex: 1 }}
                  value={input}
                  onChange={(e) => setInput(e.target.value)}
                  placeholder="指令 Agent 绘电路、加端口或调参…"
                />
                <button
                  type="submit"
                  className="btn primary"
                  disabled={running || !input.trim()}
                  aria-label="发送"
                >
                  <Send size={13} />
                </button>
              </form>
            </>
          )}
        </div>
      ) : (
        <div className="inspector-body">
          <div className="section-label">LLM 接口（OpenAI 兼容 Tool Calling）</div>
          <div className="btn-group" style={{ marginBottom: 8, flexWrap: "wrap" }}>
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => saveCfg({ ...cfg, baseUrl: "https://api.openai.com/v1", model: "gpt-4o-mini" })}
            >
              OpenAI
            </button>
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => saveCfg({ ...cfg, baseUrl: "https://api.deepseek.com/v1", model: "deepseek-chat" })}
            >
              DeepSeek
            </button>
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => saveCfg({ baseUrl: "http://127.0.0.1:11434/v1", model: "qwen2.5:14b", apiKey: "" })}
            >
              Ollama 本地
            </button>
          </div>

          <div className="param-list">
            <label className="field">
              <span>Base URL</span>
              <input
                className="input numeric"
                value={cfg.baseUrl}
                onChange={(e) => saveCfg({ ...cfg, baseUrl: e.target.value })}
                placeholder="https://api.openai.com/v1"
              />
            </label>
            <label className="field">
              <span>Model</span>
              <input
                className="input numeric"
                value={cfg.model}
                onChange={(e) => saveCfg({ ...cfg, model: e.target.value })}
                placeholder="gpt-4o-mini / deepseek-chat / qwen2.5"
              />
            </label>
            <label className="field">
              <span>API Key（本地 Ollama 可留空，仅存浏览器本地）</span>
              <input
                type="password"
                className="input numeric"
                value={cfg.apiKey}
                onChange={(e) => saveCfg({ ...cfg, apiKey: e.target.value })}
                placeholder="sk-..."
              />
            </label>
          </div>

          <div className="el-section">
            <div className="row" style={{ marginBottom: 6 }}>
              <span className="section-label" style={{ marginBottom: 0 }}>
                MCP 实时画布接入（25 个工具）
              </span>
              <button type="button" className="btn btn-xs" onClick={handleCopyMcp}>
                {copiedMcp ? <Check size={11} /> : <Copy size={11} />}
                {copiedMcp ? "已复制" : "复制"}
              </button>
            </div>
            <p className="muted" style={{ margin: "0 0 6px" }}>
              接入后外部 Agent 享有与界面 100% 对等的能力，可实时绘器件、旋转镜像排布、封装子电路、连线、设计 I/II/III 型补偿、跑负载/线性阶跃、FFT/蒙特卡洛/优化并同步至本页面：
            </p>
            <pre className="json-mini">{MCP_SNIPPET}</pre>
            <div className="muted" style={{ marginTop: 6, lineHeight: 1.55 }}>
              <strong>画布绘图 (12)：</strong>get_schematic · new_schematic · set_schematic · add_element · update_element · remove_element · transform_element · manage_subcircuit · connect_pins · add_port · set_parameter · run_simulation
              <br />
              <strong>仿真与设计 (13)：</strong>validate_circuit · run_pop · run_transient · run_ac_bode · sweep_params · analyze_stability · run_monte_carlo · design_compensator · run_fft_spectrum · measure_waveform · optimize_design · run_step_response · import_model
            </div>
          </div>
        </div>
      )}
    </aside>
  );
}
