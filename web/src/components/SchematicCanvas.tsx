import { useCallback, useEffect, useMemo, useState } from "react";
import {
  Background,
  Controls,
  MiniMap,
  ReactFlow,
  applyNodeChanges,
  useReactFlow,
  type Node,
  type NodeChange,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import { RotateCcw } from "lucide-react";
import type { CircuitIR, ProbeChannel, SimMetrics } from "../types";
import { buildCircuitGraph, type CircuitNodeData } from "../lib/circuitLayout";
import { CircuitNode } from "./CircuitNode";

const nodeTypes = { circuit: CircuitNode };

function AutoFitOnCircuitChange({ signature }: { signature: string }) {
  const { fitView } = useReactFlow();
  useEffect(() => {
    if (!signature) return;
    const t = window.setTimeout(() => {
      void fitView({ padding: 0.16, duration: 180 });
    }, 30);
    return () => window.clearTimeout(t);
  }, [signature, fitView]);
  return null;
}

interface SchematicCanvasProps {
  circuit: CircuitIR | null;
  overrides: Record<string, number>;
  selectedId: string | null;
  toolMode: "select" | "probe";
  activeChannels: Set<ProbeChannel>;
  metrics: SimMetrics | null | undefined;
  onSelectElement: (id: string | null) => void;
  onToggleProbeChannel: (ch: ProbeChannel) => void;
}

export function SchematicCanvas({
  circuit,
  overrides,
  selectedId,
  toolMode,
  activeChannels,
  metrics,
  onSelectElement,
  onToggleProbeChannel,
}: SchematicCanvasProps) {
  const [customPos, setCustomPos] = useState<Record<string, { x: number; y: number }>>({});

  // Reset manual positions whenever switching to a different circuit
  const circuitSignature = circuit
    ? `${circuit.meta?.name ?? ""}:${circuit.elements.map((e) => e.id).join(",")}`
    : "";
  useEffect(() => {
    setCustomPos({});
  }, [circuitSignature]);

  const { nodes: computedNodes, edges } = useMemo(
    () =>
      buildCircuitGraph(
        circuit,
        overrides,
        selectedId,
        toolMode,
        activeChannels,
        metrics,
        customPos
      ),
    [circuit, overrides, selectedId, toolMode, activeChannels, metrics, customPos]
  );

  const [nodes, setNodes] = useState<Node<CircuitNodeData>[]>(computedNodes);

  useEffect(() => {
    setNodes(computedNodes);
  }, [computedNodes]);

  const onNodesChange = useCallback((changes: NodeChange<Node<CircuitNodeData>>[]) => {
    setNodes((nds) => applyNodeChanges(changes, nds));
    for (const c of changes) {
      if (c.type === "position" && c.position) {
        const pos = c.position;
        setCustomPos((prev) => ({ ...prev, [c.id]: pos }));
      }
    }
  }, []);

  const handleNodeClick = useCallback(
    (_: unknown, node: Node<CircuitNodeData>) => {
      if (toolMode === "probe" && node.data?.probeChannel) {
        onToggleProbeChannel(node.data.probeChannel);
      } else {
        onSelectElement(node.id);
      }
    },
    [toolMode, onSelectElement, onToggleProbeChannel]
  );

  return (
    <div className={`canvas-wrap ${toolMode === "probe" ? "cursor-probe" : ""}`}>
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        onNodesChange={onNodesChange}
        onNodeClick={handleNodeClick}
        onPaneClick={() => onSelectElement(null)}
        fitView
        fitViewOptions={{ padding: 0.22 }}
        minZoom={0.35}
        maxZoom={2.0}
        proOptions={{ hideAttribution: true }}
      >
        <Background gap={24} size={1} color="var(--dot)" />
        <AutoFitOnCircuitChange signature={circuitSignature} />
        <Controls position="bottom-left" showInteractive={false} />
        <MiniMap
          position="bottom-right"
          pannable
          zoomable
          style={{ width: 132, height: 76, background: "var(--panel)", border: "1px solid var(--border)" }}
          nodeColor={(n) => ((n.data as CircuitNodeData)?.isControl ? "var(--ch2)" : "var(--ch1)")}
          maskColor="color-mix(in srgb, var(--bg) 65%, transparent)"
        />
      </ReactFlow>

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
    </div>
  );
}
