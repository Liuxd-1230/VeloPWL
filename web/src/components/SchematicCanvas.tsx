import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Background,
  ConnectionMode,
  Controls,
  MiniMap,
  ReactFlow,
  applyNodeChanges,
  useReactFlow,
  type Connection,
  type Edge,
  type NodeChange,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import { RotateCcw, Scissors } from "lucide-react";
import type { CircuitIR, ProbeSubMode, SimMetrics, ViewSettings } from "../types";
import {
  buildCircuitGraph,
  getElementPins,
  isControlElement,
  type AcVisualSpec,
  type AnySchematicNode,
  type CircuitEdgeData,
  type CircuitNodeData,
} from "../lib/circuitLayout";
import { CircuitNode, JunctionNode } from "./CircuitNode";

const nodeTypes = { circuit: CircuitNode, junction: JunctionNode };

function AutoFitOnCircuitChange({ signature }: { signature: string }) {
  const { fitView } = useReactFlow();
  useEffect(() => {
    if (!signature) return;
    const t = window.setTimeout(() => {
      void fitView({ padding: 0.18, duration: 180 });
    }, 30);
    return () => window.clearTimeout(t);
  }, [signature, fitView]);
  return null;
}

interface SchematicCanvasProps {
  circuit: CircuitIR | null;
  overrides: Record<string, number>;
  selectedId: string | null;
  lastAddedId: string | null;
  toolMode: "select" | "probe";
  probeSubMode: ProbeSubMode;
  probedExprs: Set<string>;
  metrics: SimMetrics | null | undefined;
  viewSettings: ViewSettings;
  acVisual: AcVisualSpec | null;
  onSelectElement: (id: string | null) => void;
  onProbeTrigger: (expr: string) => void;
  onConnectPins: (
    srcId: string,
    srcHandle: string | null | undefined,
    dstId: string,
    dstHandle: string | null | undefined
  ) => void;
  onDisconnectEdge: (targetId: string, netName: string) => void;
  onRenameNetLabel: (oldNet: string, newNet: string) => void;
}

export function SchematicCanvas({
  circuit,
  overrides,
  selectedId,
  lastAddedId,
  toolMode,
  probeSubMode,
  probedExprs,
  metrics,
  viewSettings,
  acVisual,
  onSelectElement,
  onProbeTrigger,
  onConnectPins,
  onDisconnectEdge,
  onRenameNetLabel,
}: SchematicCanvasProps) {
  const [customPos, setCustomPos] = useState<Record<string, { x: number; y: number }>>({});
  const [selectedEdge, setSelectedEdge] = useState<{
    id: string;
    targetId: string;
    netName: string;
  } | null>(null);
  const [netLabelDraft, setNetLabelDraft] = useState("");

  const circuitNameSig = circuit?.meta?.name ?? "";
  useEffect(() => {
    setCustomPos({});
    setSelectedEdge(null);
  }, [circuitNameSig]);

  useEffect(() => {
    if (!selectedEdge) return;
    const onKey = (ev: KeyboardEvent) => {
      const tag = (ev.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (ev.key === "Delete" || ev.key === "Backspace") {
        ev.preventDefault();
        onDisconnectEdge(selectedEdge.targetId, selectedEdge.netName);
        setSelectedEdge(null);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [selectedEdge, onDisconnectEdge]);

  // Place newly added element into clear free canvas space so it never overlaps existing components
  useEffect(() => {
    if (!lastAddedId) return;
    setCustomPos((prev) => {
      if (prev[lastAddedId]) return prev;
      const count = Object.keys(prev).length;
      return {
        ...prev,
        [lastAddedId]: { x: 820 + (count % 2) * 140, y: 60 + Math.floor(count / 2) * 110 },
      };
    });
  }, [lastAddedId]);

  const { nodes: computedNodes, edges } = useMemo(
    () =>
      buildCircuitGraph(
        circuit,
        overrides,
        selectedId,
        selectedEdge?.id ?? null,
        toolMode,
        probedExprs,
        metrics,
        viewSettings.cleanSchematic,
        viewSettings.showProbeBadges,
        viewSettings.showAcMarkers,
        acVisual,
        customPos
      ),
    [
      circuit,
      overrides,
      selectedId,
      selectedEdge?.id,
      toolMode,
      probedExprs,
      metrics,
      viewSettings.cleanSchematic,
      viewSettings.showProbeBadges,
      viewSettings.showAcMarkers,
      acVisual,
      customPos,
    ]
  );

  const [nodes, setNodes] = useState<AnySchematicNode[]>(computedNodes);

  useEffect(() => {
    setNodes(computedNodes);
  }, [computedNodes]);

  const onNodesChange = useCallback((changes: NodeChange<AnySchematicNode>[]) => {
    setNodes((nds) => applyNodeChanges(changes, nds));
    for (const c of changes) {
      if (c.type === "position" && c.position && !c.id.startsWith("__junc_")) {
        const pos = c.position;
        setCustomPos((prev) => ({ ...prev, [c.id]: pos }));
      }
    }
  }, []);

  const handleNodeClick = useCallback(
    (_: unknown, node: AnySchematicNode) => {
      if (node.type === "junction") return;
      setSelectedEdge(null);
      if (toolMode !== "probe" || !circuit) {
        onSelectElement(node.id);
        return;
      }
      const el = (node.data as CircuitNodeData).element;
      const gnd = circuit.ground || "gnd";
      const pins = getElementPins(el, gnd);

      if (probeSubMode === "voltage") {
        const nonGnd = pins.elecNodes.find((n) => n !== gnd);
        if (nonGnd) {
          onProbeTrigger(`v(${nonGnd})`);
        } else if (pins.signalOutput) {
          onProbeTrigger(`s(${pins.signalOutput})`);
        }
        return;
      }

      if (probeSubMode === "current") {
        if (!isControlElement(el)) {
          onProbeTrigger(`i(${el.id})`);
        } else if (pins.signalOutput) {
          onProbeTrigger(`s(${pins.signalOutput})`);
        }
        return;
      }

      if (pins.signalOutput) {
        onProbeTrigger(`s(${pins.signalOutput})`);
      } else {
        onProbeTrigger(`i(${el.id})`);
      }
    },
    [toolMode, probeSubMode, circuit, onSelectElement, onProbeTrigger]
  );

  const handleEdgeClick = useCallback(
    (_: unknown, edge: Edge<CircuitEdgeData>) => {
      const d = edge.data;
      if (!d?.netName) return;
      if (toolMode === "probe") {
        if (d.edgeKind === "signal") {
          onProbeTrigger(`s(${d.netName})`);
        } else {
          onProbeTrigger(`v(${d.netName})`);
        }
        return;
      }
      // Select edge so user can highlight, rename net Label, or disconnect it
      onSelectElement(null);
      setSelectedEdge({ id: edge.id, targetId: edge.target, netName: d.netName });
      setNetLabelDraft(d.netName);
    },
    [toolMode, onProbeTrigger, onSelectElement]
  );

  const handleConnect = useCallback(
    (conn: Connection) => {
      if (conn.source && conn.target) {
        onConnectPins(conn.source, conn.sourceHandle, conn.target, conn.targetHandle);
      }
    },
    [onConnectPins]
  );

  return (
    <div className={`canvas-wrap ${toolMode === "probe" ? "cursor-probe" : ""}`}>
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        connectionMode={ConnectionMode.Loose}
        onNodesChange={onNodesChange}
        onNodeClick={handleNodeClick}
        onEdgeClick={handleEdgeClick}
        onConnect={handleConnect}
        onPaneClick={() => {
          onSelectElement(null);
          setSelectedEdge(null);
        }}
        fitView
        fitViewOptions={{ padding: 0.2 }}
        minZoom={0.35}
        maxZoom={2.2}
        proOptions={{ hideAttribution: true }}
      >
        <Background gap={24} size={1} color="var(--dot)" />
        <AutoFitOnCircuitChange signature={circuitNameSig} />
        <Controls position="bottom-left" showInteractive={false} />
        {viewSettings.showMinimap && (
          <MiniMap
            position="bottom-right"
            pannable
            zoomable
            style={{
              width: 132,
              height: 76,
              background: "var(--panel)",
              border: "1px solid var(--border)",
            }}
            nodeColor={(n) => ((n.data as CircuitNodeData)?.isControl ? "var(--ch2)" : "var(--ch1)")}
            maskColor="color-mix(in srgb, var(--bg) 65%, transparent)"
          />
        )}
      </ReactFlow>

      {selectedEdge && toolMode === "select" && (
        <div className="edge-action-bar">
          <span className="muted">网络 Label:</span>
          <input
            type="text"
            className="input-xs numeric"
            style={{ width: 92 }}
            value={netLabelDraft}
            onChange={(e) => setNetLabelDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === "Enter" && netLabelDraft.trim()) {
                onRenameNetLabel(selectedEdge.netName, netLabelDraft.trim());
                setSelectedEdge(null);
              }
            }}
            title="输入新网络标签名并回车重命名"
          />
          <button
            type="button"
            className="btn btn-xs primary"
            onClick={() => {
              if (netLabelDraft.trim()) {
                onRenameNetLabel(selectedEdge.netName, netLabelDraft.trim());
                setSelectedEdge(null);
              }
            }}
          >
            改 Label
          </button>
          <button
            type="button"
            className="btn btn-xs"
            onClick={() => {
              onDisconnectEdge(selectedEdge.targetId, selectedEdge.netName);
              setSelectedEdge(null);
            }}
          >
            <Scissors size={12} /> 断开
          </button>
        </div>
      )}

      {toolMode === "probe" && (
        <div className="probe-guide-bar">
          {probeSubMode === "auto"
            ? "探针(自动)：点连线 = 电压 v(net) · 点器件 = 电流 i(dev) · 点控制块 = 信号 s(sig)"
            : probeSubMode === "voltage"
              ? "电压探针：点击连线或器件添加节点电压 v(net)"
              : "电流探针：点击功率器件添加支路电流 i(dev)"}
        </div>
      )}

      {Object.keys(customPos).length > 0 && !viewSettings.showLegend && (
        <button
          type="button"
          className="btn btn-xs canvas-relayout-btn"
          onClick={() => setCustomPos({})}
          title="恢复标准垂直对齐原理图布局"
        >
          <RotateCcw size={11} /> 整理布局
        </button>
      )}

      {viewSettings.showLegend && (
        <div className="canvas-legend">
          <span className="legend-chip">
            <span className="dot pwr" /> 功率级
          </span>
          <span className="legend-chip">
            <span className="dot ctrl" /> 控制环路
          </span>
          {Object.keys(customPos).length > 0 && (
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => setCustomPos({})}
              title="重置自动布局"
            >
              <RotateCcw size={12} /> 重置布局
            </button>
          )}
        </div>
      )}
    </div>
  );
}
