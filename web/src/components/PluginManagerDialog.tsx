import { useEffect, useRef, useState } from "react";
import {
  Blocks,
  Box,
  CheckCircle2,
  Code2,
  FileCode2,
  FolderPlus,
  Globe,
  Layers,
  Play,
  Puzzle,
  RefreshCw,
  Trash2,
  Upload,
  XCircle,
} from "lucide-react";
import {
  apiCanvasTool,
  apiDeletePlugin,
  apiInstallPlugin,
  apiListPlugins,
  apiTogglePlugin,
  pluginAssetUrl,
  type InstalledPluginInfo,
  type PluginCommandContrib,
  type PluginPanelContrib,
} from "../api";
import type { CircuitIR, SimMetrics, StabilityReport } from "../types";
import { ModalDialog } from "./ModalDialog";
import { RichMarkdown } from "./RichMarkdown";

interface Props {
  open: boolean;
  onClose: () => void;
  circuit: CircuitIR | null;
  metrics: SimMetrics | null | undefined;
  stability: StabilityReport | null;
  onLoadCircuit: (ir: CircuitIR) => boolean;
  onCircuitMutated: () => void;
  onTriggerRun: (mode: "all" | "pop" | "transient" | "ac") => void;
  onPluginCountChange?: (enabledCount: number) => void;
}

type PluginTab = "installed" | "runner" | "install";

type ActiveRunner =
  | { kind: "panel"; plugin: InstalledPluginInfo; panel: PluginPanelContrib }
  | { kind: "command"; plugin: InstalledPluginInfo; command: PluginCommandContrib };

export function PluginManagerDialog({
  open,
  onClose,
  circuit,
  metrics,
  stability,
  onLoadCircuit,
  onCircuitMutated,
  onTriggerRun,
  onPluginCountChange,
}: Props) {
  const [tab, setTab] = useState<PluginTab>("installed");
  const [plugins, setPlugins] = useState<InstalledPluginInfo[]>([]);
  const [pluginsDir, setPluginsDir] = useState<string>("");
  const [loading, setLoading] = useState(false);
  const [banner, setBanner] = useState<{ kind: "ok" | "err"; text: string } | null>(null);

  const [runner, setRunner] = useState<ActiveRunner | null>(null);
  const [cmdInputs, setCmdInputs] = useState<Record<string, string>>({});
  const [cmdOutputMd, setCmdOutputMd] = useState<string | null>(null);
  const [cmdRunning, setCmdRunning] = useState(false);

  // Install & Scaffold states
  const [zipUrl, setZipUrl] = useState("");
  const [scafId, setScafId] = useState("community.my-tool");
  const [scafName, setScafName] = useState("我的电源设计插件");
  const [scafAuthor, setScafAuthor] = useState("Community");
  const [scafDesc, setScafDesc] = useState("自定义电路分析与快捷工具面板");
  const [busyInstall, setBusyInstall] = useState(false);

  const panelFrameRef = useRef<HTMLIFrameElement | null>(null);
  const cmdFrameRef = useRef<HTMLIFrameElement | null>(null);

  const refresh = async () => {
    setLoading(true);
    try {
      const res = await apiListPlugins();
      setPlugins(res.plugins ?? []);
      setPluginsDir(res.pluginsDir ?? "");
      onPluginCountChange?.((res.plugins ?? []).filter((p) => p.enabled).length);
    } catch (e) {
      setBanner({ kind: "err", text: `加载插件列表失败：${e instanceof Error ? e.message : e}` });
    } finally {
      setLoading(false);
    }
  };

  useEffect(() => {
    void refresh();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    if (open) {
      setBanner(null);
      void refresh();
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open]);

  // Keep latest context in a ref so the postMessage bridge always serves fresh workbench state
  const ctxRef = useRef({ circuit, metrics, stability, onLoadCircuit, onCircuitMutated, onTriggerRun });
  ctxRef.current = { circuit, metrics, stability, onLoadCircuit, onCircuitMutated, onTriggerRun };

  // VeloPWL Plugin Bridge (postMessage SDK v1) for sandboxed panel & command iframes
  useEffect(() => {
    const handler = async (ev: MessageEvent) => {
      const msg = ev.data;
      if (!msg || msg.__velopwl_plugin !== "request") return;
      const srcWin = ev.source as Window | null;
      if (!srcWin) return;
      // Only answer messages coming from our own sandboxed plugin iframes
      if (
        srcWin !== panelFrameRef.current?.contentWindow &&
        srcWin !== cmdFrameRef.current?.contentWindow
      ) {
        return;
      }

      const reply = (result?: unknown, error?: string) => {
        srcWin.postMessage(
          { __velopwl_plugin: "response", reqId: msg.reqId, result, error },
          "*"
        );
      };

      try {
        const { method, params } = msg;
        const cur = ctxRef.current;
        if (method === "getContext") {
          reply({ circuit: cur.circuit, metrics: cur.metrics ?? null, stability: cur.stability ?? null });
        } else if (method === "getCircuit") {
          reply(cur.circuit);
        } else if (method === "loadCircuit") {
          if (!params?.circuit) throw new Error("missing circuit payload");
          const ok = cur.onLoadCircuit(params.circuit as CircuitIR);
          reply(ok ? { ok } : { ok, error: "已取消替换原理图" });
        } else if (method === "addElements") {
          const els = Array.isArray(params?.elements) ? params.elements : [];
          if (params?.params && typeof params.params === "object") {
            for (const [k, v] of Object.entries(params.params as Record<string, number>)) {
              if (typeof v === "number") {
                await apiCanvasTool("set_parameter", { param: k, value: v });
              }
            }
          }
          const added: string[] = [];
          for (const el of els) {
            const res = await apiCanvasTool("add_element", { element: el });
            if (res?.id) added.push(String(res.id));
          }
          cur.onCircuitMutated();
          reply({ ok: true, added });
        } else if (method === "setParameter") {
          await apiCanvasTool("set_parameter", {
            param: String(params?.param ?? ""),
            value: Number(params?.value ?? 0),
          });
          cur.onCircuitMutated();
          reply({ ok: true });
        } else if (method === "runSimulation") {
          const mode = (params?.mode ?? "all") as "all" | "pop" | "transient" | "ac";
          cur.onTriggerRun(mode);
          reply({ ok: true });
        } else if (method === "notify") {
          setBanner({ kind: "ok", text: String(params?.message ?? "插件操作已完成") });
          reply({ ok: true });
        } else {
          reply(undefined, `unsupported plugin bridge method: ${method}`);
        }
      } catch (e) {
        reply(undefined, e instanceof Error ? e.message : String(e));
      }
    };

    window.addEventListener("message", handler);
    return () => window.removeEventListener("message", handler);
  }, []);

  const handleLoadTemplate = async (plugin: InstalledPluginInfo, file: string, title: string) => {
    try {
      const r = await fetch(pluginAssetUrl(plugin.id, file));
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const ir = (await r.json()) as CircuitIR;
      if (!onLoadCircuit(ir)) return;
      setBanner({ kind: "ok", text: `已载入插件模板「${title}」到画布。` });
      onClose();
    } catch (e) {
      setBanner({ kind: "err", text: `载入模板失败：${e instanceof Error ? e.message : e}` });
    }
  };

  const handleInsertMacro = async (plugin: InstalledPluginInfo, file: string, title: string) => {
    try {
      const r = await fetch(pluginAssetUrl(plugin.id, file));
      if (!r.ok) throw new Error(`HTTP ${r.status}`);
      const mac = (await r.json()) as {
        elements?: Record<string, unknown>[];
        parameters?: Record<string, number>;
      };
      if (mac.parameters) {
        for (const [k, v] of Object.entries(mac.parameters)) {
          if (typeof v === "number") {
            await apiCanvasTool("set_parameter", { param: k, value: v });
          }
        }
      }
      const suffix = Math.floor(Math.random() * 90 + 10);
      let count = 0;
      for (const rawEl of mac.elements ?? []) {
        const el = { ...rawEl };
        try {
          await apiCanvasTool("add_element", { element: el });
          count++;
        } catch {
          // If element ID already exists on canvas, append suffix and retry cleanly
          if (typeof el.id === "string") {
            el.id = `${el.id}_${suffix}`;
            await apiCanvasTool("add_element", { element: el });
            count++;
          }
        }
      }
      onCircuitMutated();
      setBanner({ kind: "ok", text: `已向当前画布插入模块「${title}」（新增 ${count} 个元件）。` });
    } catch (e) {
      setBanner({ kind: "err", text: `插入模块失败：${e instanceof Error ? e.message : e}` });
    }
  };

  const openCommandRunner = (plugin: InstalledPluginInfo, cmd: PluginCommandContrib) => {
    const init: Record<string, string> = {};
    for (const inp of cmd.inputs ?? []) {
      init[inp.key] = inp.default !== undefined && inp.default !== null ? String(inp.default) : "";
    }
    setCmdInputs(init);
    setCmdOutputMd(null);
    setRunner({ kind: "command", plugin, command: cmd });
    setTab("runner");
  };

  const executeSandboxCommand = async () => {
    if (!runner || runner.kind !== "command") return;
    setCmdRunning(true);
    setCmdOutputMd(null);
    setBanner(null);

    try {
      const scriptUrl = pluginAssetUrl(runner.plugin.id, runner.command.script);
      const parsedInputs: Record<string, unknown> = {};
      for (const inp of runner.command.inputs ?? []) {
        const raw = cmdInputs[inp.key] ?? "";
        parsedInputs[inp.key] = inp.type === "number" ? Number(raw) : raw;
      }

      const resultMd = await new Promise<string>((resolve, reject) => {
        const iframe = cmdFrameRef.current;
        if (!iframe) return reject(new Error("沙箱运行容器未就绪"));

        const runId = `cmd_${Date.now()}`;
        const timer = window.setTimeout(() => {
          window.removeEventListener("message", onDone);
          reject(new Error("插件命令执行超时（15s）"));
        }, 15_000);

        const onDone = (ev: MessageEvent) => {
          const d = ev.data;
          if (!d || d.__velopwl_cmd_done !== runId) return;
          window.clearTimeout(timer);
          window.removeEventListener("message", onDone);
          if (d.error) reject(new Error(String(d.error)));
          else resolve(String(d.markdown ?? JSON.stringify(d.result ?? "执行完成", null, 2)));
        };
        window.addEventListener("message", onDone);

        const safeInputs = JSON.stringify(parsedInputs).replace(/</g, "\\u003c");
        iframe.srcdoc = `<!doctype html><html><head><meta charset="utf-8"><script src="/api/plugins/sdk.js"></script><script src="${scriptUrl}"></script></head><body><script>
(async () => {
  try {
    if (typeof window.VeloPWLCommand !== "function") {
      throw new Error("插件脚本未定义 window.VeloPWLCommand(inputs, api)");
    }
    const res = await window.VeloPWLCommand(${safeInputs}, window.VeloPWL);
    window.parent.postMessage({
      __velopwl_cmd_done: ${JSON.stringify(runId)},
      markdown: typeof res === "string" ? res : (res && res.markdown ? res.markdown : undefined),
      result: res
    }, "*");
  } catch (err) {
    window.parent.postMessage({
      __velopwl_cmd_done: ${JSON.stringify(runId)},
      error: err && err.message ? err.message : String(err)
    }, "*");
  }
})();
</script></body></html>`;
      });

      setCmdOutputMd(resultMd);
    } catch (e) {
      setBanner({ kind: "err", text: `命令执行失败：${e instanceof Error ? e.message : e}` });
    } finally {
      setCmdRunning(false);
    }
  };

  const handleToggle = async (plugin: InstalledPluginInfo) => {
    try {
      await apiTogglePlugin(plugin.id, !plugin.enabled);
      await refresh();
    } catch (e) {
      setBanner({ kind: "err", text: e instanceof Error ? e.message : String(e) });
    }
  };

  const handleDelete = async (plugin: InstalledPluginInfo) => {
    try {
      await apiDeletePlugin(plugin.id);
      setBanner({ kind: "ok", text: `已卸载插件「${plugin.name}」。` });
      if (runner?.plugin.id === plugin.id) setRunner(null);
      await refresh();
    } catch (e) {
      setBanner({ kind: "err", text: e instanceof Error ? e.message : String(e) });
    }
  };

  const handleZipUpload = async (file: File) => {
    setBusyInstall(true);
    setBanner(null);
    try {
      const buf = await file.arrayBuffer();
      let bin = "";
      const bytes = new Uint8Array(buf);
      for (let i = 0; i < bytes.length; i++) bin += String.fromCharCode(bytes[i]);
      const zipBase64 = btoa(bin);
      const res = await apiInstallPlugin({ mode: "zip_base64", zipBase64 });
      setBanner({ kind: "ok", text: `已安装社区插件「${res.plugin.name}」(${res.plugin.id} v${res.plugin.version})！` });
      await refresh();
      setTab("installed");
    } catch (e) {
      setBanner({ kind: "err", text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusyInstall(false);
    }
  };

  const handleUrlInstall = async () => {
    if (!zipUrl.trim()) return;
    setBusyInstall(true);
    setBanner(null);
    try {
      const res = await apiInstallPlugin({ mode: "url", url: zipUrl.trim() });
      setZipUrl("");
      setBanner({ kind: "ok", text: `已从远端安装插件「${res.plugin.name}」(${res.plugin.id})！` });
      await refresh();
      setTab("installed");
    } catch (e) {
      setBanner({ kind: "err", text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusyInstall(false);
    }
  };

  const handleScaffold = async () => {
    setBusyInstall(true);
    setBanner(null);
    try {
      const res = await apiInstallPlugin({
        mode: "scaffold",
        id: scafId.trim(),
        name: scafName.trim(),
        author: scafAuthor.trim(),
        description: scafDesc.trim(),
      });
      setBanner({
        kind: "ok",
        text: `已生成插件脚手架「${res.plugin.name}」至 ${res.plugin.rootDir}`,
      });
      await refresh();
      setTab("installed");
    } catch (e) {
      setBanner({ kind: "err", text: e instanceof Error ? e.message : String(e) });
    } finally {
      setBusyInstall(false);
    }
  };

  return (
    <ModalDialog open={open} onClose={onClose} title="插件中心" subtitle="Plugin SDK v1 · 沙箱隔离" wide>
      <div className="plugin-modal">
        <div className="row" style={{ marginBottom: 10 }}>
          <div className="seg seg-sm">
            <button
              type="button"
              className={tab === "installed" ? "active" : ""}
              onClick={() => setTab("installed")}
            >
              <Puzzle size={12} /> 已安装 ({plugins.length})
            </button>
            <button
              type="button"
              className={tab === "runner" ? "active" : ""}
              onClick={() => setTab("runner")}
            >
              <Play size={12} /> 插件运行台
            </button>
            <button
              type="button"
              className={tab === "install" ? "active" : ""}
              onClick={() => setTab("install")}
            >
              <FolderPlus size={12} /> 安装与开发插件
            </button>
          </div>
          <button
            type="button"
            className="btn btn-xs"
            onClick={() => void refresh()}
            disabled={loading}
          >
            <RefreshCw size={11} className={loading ? "spin" : ""} /> 刷新目录
          </button>
        </div>

        {banner && (
          <div className={`agent-feedback ${banner.kind}`} style={{ marginBottom: 10 }}>
            {banner.kind === "ok" ? <CheckCircle2 size={13} /> : <XCircle size={13} />}
            <span>{banner.text}</span>
          </div>
        )}

        {tab === "installed" && (
          <div className="plugin-list">
            {plugins.length === 0 ? (
              <div className="muted" style={{ padding: 16, textAlign: "center" }}>
                暂未发现插件，可前往「安装与开发插件」上传社区 `.zip` 包或一键生成开发脚手架。
              </div>
            ) : (
              plugins.map((p) => (
                <div key={p.id} className={`plugin-card ${p.enabled ? "" : "disabled"}`}>
                  <div className="row" style={{ alignItems: "flex-start" }}>
                    <div>
                      <div style={{ display: "flex", alignItems: "center", gap: 6, flexWrap: "wrap" }}>
                        <strong style={{ fontSize: 13 }}>{p.name}</strong>
                        <span className="plugin-badge numeric">v{p.version}</span>
                        <span className="plugin-badge">{p.builtin ? "官方示例" : "社区插件"}</span>
                        <span className="muted numeric" style={{ fontSize: 11 }}>{p.id}</span>
                      </div>
                      <div className="muted" style={{ fontSize: 12, marginTop: 4, lineHeight: 1.45 }}>
                        {p.description}
                      </div>
                    </div>

                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                      <button
                        type="button"
                        className={`btn btn-xs ${p.enabled ? "primary" : ""}`}
                        onClick={() => void handleToggle(p)}
                      >
                        {p.enabled ? "已启用" : "已禁用"}
                      </button>
                      {!p.builtin && (
                        <button
                          type="button"
                          className="icon-btn"
                          onClick={() => void handleDelete(p)}
                          title="卸载此插件"
                          aria-label={`卸载 ${p.name}`}
                        >
                          <Trash2 size={13} />
                        </button>
                      )}
                    </div>
                  </div>

                  {p.enabled && (
                    <div className="plugin-actions">
                      {p.contributes.templates.map((t) => (
                        <button
                          key={`tpl-${t.id}`}
                          type="button"
                          className="btn btn-xs"
                          onClick={() => void handleLoadTemplate(p, t.file, t.name)}
                          title={t.description}
                        >
                          <Layers size={11} /> 载入模板：{t.name}
                        </button>
                      ))}
                      {p.contributes.macros.map((m) => (
                        <button
                          key={`mac-${m.id}`}
                          type="button"
                          className="btn btn-xs"
                          onClick={() => void handleInsertMacro(p, m.file, m.name)}
                          title={m.description}
                        >
                          <Box size={11} /> 插入模块：{m.name}
                        </button>
                      ))}
                      {p.contributes.commands.map((c) => (
                        <button
                          key={`cmd-${c.id}`}
                          type="button"
                          className="btn btn-xs"
                          onClick={() => openCommandRunner(p, c)}
                          title={c.description}
                        >
                          <Code2 size={11} /> 运行命令：{c.title}
                        </button>
                      ))}
                      {p.contributes.panels.map((pan) => (
                        <button
                          key={`pan-${pan.id}`}
                          type="button"
                          className="btn btn-xs primary"
                          onClick={() => {
                            setRunner({ kind: "panel", plugin: p, panel: pan });
                            setTab("runner");
                          }}
                          title={pan.description}
                        >
                          <Blocks size={11} /> 打开面板：{pan.title}
                        </button>
                      ))}
                    </div>
                  )}
                </div>
              ))
            )}
          </div>
        )}

        {tab === "runner" && (
          <div className="plugin-runner">
            {!runner ? (
              <div className="muted" style={{ padding: 24, textAlign: "center" }}>
                请先在「已安装」标签中选择某个插件的「运行命令」或「打开面板」。
              </div>
            ) : runner.kind === "panel" ? (
              <div>
                <div className="row" style={{ marginBottom: 8 }}>
                  <div>
                    <strong>{runner.panel.title}</strong>
                    <span className="muted" style={{ marginLeft: 8, fontSize: 11 }}>
                      {runner.plugin.name} · 沙箱安全隔离 (iframe sandbox)
                    </span>
                  </div>
                </div>
                <iframe
                  ref={panelFrameRef}
                  title={runner.panel.title}
                  sandbox="allow-scripts"
                  src={pluginAssetUrl(runner.plugin.id, runner.panel.entry)}
                  className="plugin-iframe"
                />
              </div>
            ) : (
              <div>
                <div style={{ marginBottom: 8 }}>
                  <strong>{runner.command.title}</strong>
                  <div className="muted" style={{ fontSize: 11.5, marginTop: 2 }}>
                    {runner.command.description}
                  </div>
                </div>
                {runner.command.inputs.length > 0 && (
                  <div className="plugin-cmd-grid">
                    {runner.command.inputs.map((inp) => (
                      <label key={inp.key} className="field">
                        <span>{inp.label}</span>
                        <input
                          type={inp.type === "number" ? "number" : "text"}
                          className="input numeric"
                          value={cmdInputs[inp.key] ?? ""}
                          onChange={(e) =>
                            setCmdInputs((prev) => ({ ...prev, [inp.key]: e.target.value }))
                          }
                        />
                      </label>
                    ))}
                  </div>
                )}
                <div style={{ marginTop: 10 }}>
                  <button
                    type="button"
                    className="btn primary"
                    onClick={() => void executeSandboxCommand()}
                    disabled={cmdRunning}
                  >
                    <Play size={12} /> {cmdRunning ? "沙箱执行中…" : "执行插件命令"}
                  </button>
                </div>

                {cmdOutputMd && (
                  <div className="plugin-cmd-output">
                    <RichMarkdown content={cmdOutputMd} />
                  </div>
                )}

                <iframe
                  ref={cmdFrameRef}
                  title="VeloPWL Command Sandbox"
                  sandbox="allow-scripts"
                  style={{ display: "none" }}
                />
              </div>
            )}
          </div>
        )}

        {tab === "install" && (
          <div className="plugin-install-grid">
            <div className="plugin-card">
              <strong style={{ fontSize: 13 }}>1. 安装社区插件包（.zip）</strong>
              <p className="muted" style={{ fontSize: 11.5, margin: "4px 0 8px" }}>
                支持本地上传或粘贴 GitHub Release `.zip` 链接，自动校验 `plugin.json` 并解压至用户插件目录（OTA 升级不覆盖）。
              </p>
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap", alignItems: "center", marginBottom: 8 }}>
                <label className="btn btn-xs primary" style={{ cursor: "pointer" }}>
                  <Upload size={11} /> 上传本地 .zip 插件包
                  <input
                    type="file"
                    accept=".zip"
                    style={{ display: "none" }}
                    disabled={busyInstall}
                    onChange={(e) => {
                      const f = e.target.files?.[0];
                      if (f) void handleZipUpload(f);
                      e.target.value = "";
                    }}
                  />
                </label>
              </div>
              <div style={{ display: "flex", gap: 6 }}>
                <input
                  className="input numeric"
                  style={{ flex: 1 }}
                  value={zipUrl}
                  onChange={(e) => setZipUrl(e.target.value)}
                  placeholder="https://github.com/.../releases/download/v1.0.0/my-plugin.zip"
                />
                <button
                  type="button"
                  className="btn btn-xs"
                  onClick={() => void handleUrlInstall()}
                  disabled={busyInstall || !zipUrl.trim()}
                >
                  <Globe size={11} /> 从 URL 安装
                </button>
              </div>
              <div className="muted numeric" style={{ fontSize: 10.5, marginTop: 8 }}>
                用户插件目录：{pluginsDir || "~/.velopwl/plugins"}
              </div>
            </div>

            <div className="plugin-card">
              <strong style={{ fontSize: 13 }}>2. 一键创建新插件开发脚手架</strong>
              <p className="muted" style={{ fontSize: 11.5, margin: "4px 0 8px" }}>
                零 Rust 编译门槛：自动生成 `plugin.json` + 沙箱命令 `scripts/inspect.js` + 交互面板 `ui/index.html`（已接入 `window.VeloPWL` SDK v1）。
              </p>
              <div className="plugin-cmd-grid">
                <label className="field">
                  <span>插件 ID（唯一标识）</span>
                  <input
                    className="input numeric"
                    value={scafId}
                    onChange={(e) => setScafId(e.target.value)}
                  />
                </label>
                <label className="field">
                  <span>插件名称</span>
                  <input
                    className="input"
                    value={scafName}
                    onChange={(e) => setScafName(e.target.value)}
                  />
                </label>
                <label className="field">
                  <span>作者</span>
                  <input
                    className="input"
                    value={scafAuthor}
                    onChange={(e) => setScafAuthor(e.target.value)}
                  />
                </label>
                <label className="field">
                  <span>简介</span>
                  <input
                    className="input"
                    value={scafDesc}
                    onChange={(e) => setScafDesc(e.target.value)}
                  />
                </label>
              </div>
              <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", marginTop: 10 }}>
                <span className="muted" style={{ fontSize: 11 }}>
                  <FileCode2 size={11} style={{ verticalAlign: "-2px" }} /> 完整规范见仓库 <code>docs/PLUGIN_DEVELOPMENT.md</code>
                </span>
                <button
                  type="button"
                  className="btn primary"
                  onClick={() => void handleScaffold()}
                  disabled={busyInstall || !scafId.trim()}
                >
                  <FolderPlus size={12} /> 生成并加载插件
                </button>
              </div>
            </div>
          </div>
        )}
      </div>
    </ModalDialog>
  );
}
