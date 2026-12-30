import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Background,
  ConnectionMode,
  Controls,
  MiniMap,
  ReactFlow,
  SelectionMode,
  applyNodeChanges,
  useReactFlow,
  type Connection,
  type Edge,
  type NodeChange,
  type OnSelectionChangeParams,
} from "@xyflow/react";
import "@xyflow/react/dist/style.css";
import {
  AlignCenterHorizontal,
  AlignCenterVertical,
  AlignHorizontalDistributeCenter,
  AlignStartHorizontal,
  AlignStartVertical,
  AlignVerticalDistributeCenter,
  BoxSelect,
  Copy,
  FlipHorizontal2,
  FlipVertical2,
  FolderArchive,
  Grid3x3,
  Layers,
  Maximize2,
  RotateCcw,
  RotateCw,
  Scissors,
  Trash2,
  Ungroup,
} from "lucide-react";
import type { AlignMode } from "../lib/circuitEdit";
import type { CircuitElement, CircuitIR, ElementLayout, ProbeSubMode, SimMetrics, ViewSettings } from "../types";
import {
  buildCircuitGraph,
  getElementPins,
  isControlElement,
  type AcVisualSpec,
  type AnySchematicNode,
  type CircuitEdgeData,
  type CircuitNodeData,
} from "../lib/circuitLayout";
import { CircuitNode, JunctionNode, SubcircuitNode } from "./CircuitNode";
import { OrthogonalEdge } from "./OrthogonalEdge";

const nodeTypes = { circuit: CircuitNode, junction: JunctionNode, subcircuit: SubcircuitNode };
const edgeTypes = { orthogonal: OrthogonalEdge };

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
  onCommitPositions: (positions: Record<string, { x: number; y: number }>) => void;
  onResetLayout: () => void;
  onRotateElements: (ids: string[], deltaDeg?: number) => void;
  onFlipElements: (ids: string[], axis: "x" | "y") => void;
  onDeleteElements: (ids: string[]) => void;
  onDuplicateElements: (
    elements: CircuitElement[],
    layout: Record<string, ElementLayout>
  ) => string[];
  onWireOffsetChange: (edgeId: string, nextOffset: number) => void;
  onWireOffsetCommit?: (edgeId: string, nextOffset: number) => void;
  onGroupSubcircuit: (memberIds: string[], name?: string) => void;
  onToggleSubcircuit: (groupId: string) => void;
  onUngroupSubcircuit: (groupId: string) => void;
  onSaveSubcircuitMacro: (groupId: string) => void;
  onAlignElements: (
    ids: string[],
    positions: Record<string, { x: number; y: number }>,
    mode: AlignMode
  ) => void;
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
  onCommitPositions,
  onResetLayout,
  onRotateElements,
  onFlipElements,
  onDeleteElements,
  onDuplicateElements,
  onWireOffsetChange,
  onWireOffsetCommit,
  onGroupSubcircuit,
  onToggleSubcircuit,
  onUngroupSubcircuit,
  onSaveSubcircuitMacro,
  onAlignElements,
}: SchematicCanvasProps) {
  const [customPos, setCustomPos] = useState<Record<string, { x: number; y: number }>>({});
  const [boxSelect, setBoxSelect] = useState(false);
  const [gridSize, setGridSize] = useState<8 | 16>(() => {
    try {
      return localStorage.getItem("velopwl.gridSize") === "8" ? 8 : 16;
    } catch {
      return 16;
    }
  });
  const toggleGridSize = () => {
    setGridSize((g) => {
      const next: 8 | 16 = g === 16 ? 8 : 16;
      try {
        localStorage.setItem("velopwl.gridSize", String(next));
      } catch {
        // ignore
      }
      return next;
    });
  };
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [selectedEdge, setSelectedEdge] = useState<{
    id: string;
    targetId: string;
    netName: string;
  } | null>(null);
  const [netLabelDraft, setNetLabelDraft] = useState("");
  const [groupNameDraft, setGroupNameDraft] = useState("");
  const [showGroupInput, setShowGroupInput] = useState(false);
  const clipboardRef = useRef<{
    elements: CircuitElement[];
    layout: Record<string, ElementLayout>;
  } | null>(null);

  const circuitNameSig = circuit?.meta?.name ?? "";
  const layoutSig = JSON.stringify(circuit?.layout ?? {});
  useEffect(() => {
    setCustomPos({});
    setSelectedEdge(null);
    setSelectedIds([]);
    setShowGroupInput(false);
  }, [circuitNameSig, layoutSig]);

  // Keep selectedIds in sync only when parent clears selection or selects a brand-new element outside current multi-selection
  useEffect(() => {
    if (!selectedId) {
      setSelectedIds((prev) => (prev.length === 1 ? [] : prev));
    } else {
      setSelectedIds((prev) => (prev.includes(selectedId) ? prev : [selectedId]));
    }
  }, [selectedId]);

  const selectedGroupId = useMemo(() => {
    if (selectedIds.length !== 1 || !circuit?.groups) return null;
    return circuit.groups.find((g) => g.id === selectedIds[0])?.id ?? null;
  }, [selectedIds, circuit?.groups]);

  const selectedElementIds = useMemo(() => {
    if (!circuit) return [];
    const elSet = new Set(circuit.elements.map((e) => e.id));
    return selectedIds.filter((id) => elSet.has(id));
  }, [selectedIds, circuit]);

  // Place newly added element into clear free canvas space so it never overlaps existing components
  useEffect(() => {
    if (!lastAddedId) return;
    setCustomPos((prev) => {
      if (prev[lastAddedId]) return prev;
      const count = Object.keys(prev).length;
      const pos = {
        x: Math.round((816 + (count % 2) * 144) / 16) * 16,
        y: Math.round((64 + Math.floor(count / 2) * 112) / 16) * 16,
      };
      return { ...prev, [lastAddedId]: pos };
    });
  }, [lastAddedId]);

  const { nodes: computedNodes, edges: rawEdges } = useMemo(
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
        customPos,
        onWireOffsetChange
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
      onWireOffsetChange,
    ]
  );
  const edges = useMemo(
    () =>
      rawEdges.map((e) => ({
        ...e,
        data: e.data ? { ...e.data, onWireOffsetCommit } : e.data,
      })),
    [rawEdges, onWireOffsetCommit]
  );

  const [nodes, setNodes] = useState<AnySchematicNode[]>(computedNodes);

  useEffect(() => {
    setNodes((prev) => {
      const prevSelected = new Map(prev.map((n) => [n.id, Boolean(n.selected)]));
      return computedNodes.map((n) => {
        const hadSel = prevSelected.get(n.id);
        return hadSel !== undefined ? { ...n, selected: hadSel } : n;
      });
    });
  }, [computedNodes]);

  // Helper to snapshot current node positions for selected elements before copying/duplicating
  const captureElementsForCopy = useCallback(
    (ids: string[]) => {
      if (!circuit) return null;
      const idSet = new Set(ids);
      const els = circuit.elements.filter((e) => idSet.has(e.id));
      if (els.length === 0) return null;
      const lay: Record<string, ElementLayout> = {};
      for (const n of nodes) {
        if (idSet.has(n.id)) {
          const prev = circuit.layout?.[n.id] ?? {};
          lay[n.id] = { ...prev, x: n.position.x, y: n.position.y };
        }
      }
      return { elements: els, layout: lay };
    },
    [circuit, nodes]
  );

  // CAD Keyboard Shortcuts: R rotate, X/Y mirror, Ctrl+C/V copy/paste, Ctrl+D duplicate, Delete batch remove
  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      const target = ev.target as HTMLElement | null;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (target?.closest?.(".uplot-host")) return;

      const key = ev.key.toLowerCase();
      if ((ev.ctrlKey || ev.metaKey) && key === "c" && selectedElementIds.length > 0) {
        ev.preventDefault();
        const snap = captureElementsForCopy(selectedElementIds);
        if (snap) clipboardRef.current = snap;
        return;
      }
      if ((ev.ctrlKey || ev.metaKey) && key === "v" && clipboardRef.current) {
        ev.preventDefault();
        const newIds = onDuplicateElements(
          clipboardRef.current.elements,
          clipboardRef.current.layout
        );
        if (newIds.length > 0) {
          setSelectedIds(newIds);
          onSelectElement(newIds[0]);
        }
        return;
      }
      if ((ev.ctrlKey || ev.metaKey) && key === "d" && selectedElementIds.length > 0) {
        ev.preventDefault();
        const snap = captureElementsForCopy(selectedElementIds);
        if (snap) {
          const newIds = onDuplicateElements(snap.elements, snap.layout);
          if (newIds.length > 0) {
            setSelectedIds(newIds);
            onSelectElement(newIds[0]);
          }
        }
        return;
      }
      if (ev.ctrlKey || ev.metaKey || ev.altKey) return;

      if (key === "r" && selectedElementIds.length > 0) {
        ev.preventDefault();
        ev.stopPropagation();
        onRotateElements(selectedElementIds, 90);
        return;
      }
      if (key === "x" && selectedElementIds.length > 0) {
        ev.preventDefault();
        onFlipElements(selectedElementIds, "x");
        return;
      }
      if (key === "y" && selectedElementIds.length > 0) {
        ev.preventDefault();
        onFlipElements(selectedElementIds, "y");
        return;
      }
      if (ev.key === "Delete" || ev.key === "Backspace") {
        if (selectedEdge) {
          ev.preventDefault();
          onDisconnectEdge(selectedEdge.targetId, selectedEdge.netName);
          setSelectedEdge(null);
        } else if (selectedElementIds.length > 0) {
          ev.preventDefault();
          onDeleteElements(selectedElementIds);
          setSelectedIds([]);
          onSelectElement(null);
        }
      }
    };
    window.addEventListener("keydown", onKey, true);
    return () => window.removeEventListener("keydown", onKey, true);
  }, [
    selectedEdge,
    selectedElementIds,
    captureElementsForCopy,
    onDisconnectEdge,
    onDeleteElements,
    onDuplicateElements,
    onRotateElements,
    onFlipElements,
    onSelectElement,
  ]);

  const onNodesChange = useCallback((changes: NodeChange<AnySchematicNode>[]) => {
    setNodes((nds) => applyNodeChanges(changes, nds));
    for (const c of changes) {
      if (c.type === "position" && c.position && !c.id.startsWith("__junc_")) {
        const pos = c.position;
        setCustomPos((prev) => ({ ...prev, [c.id]: pos }));
      }
    }
  }, []);

  const handleNodeDragStop = useCallback(
    (_: unknown, _node: AnySchematicNode, draggedNodes: AnySchematicNode[]) => {
      const batch: Record<string, { x: number; y: number }> = {};
      for (const n of draggedNodes) {
        if (!n.id.startsWith("__junc_")) {
          batch[n.id] = {
            x: Math.round(n.position.x / 8) * 8,
            y: Math.round(n.position.y / 8) * 8,
          };
        }
      }
      if (Object.keys(batch).length > 0) {
        onCommitPositions(batch);
        setCustomPos((prev) => {
          const next = { ...prev };
          for (const id of Object.keys(batch)) delete next[id];
          return next;
        });
      }
    },
    [onCommitPositions]
  );

  const handleSelectionChange = useCallback(
    ({ nodes: selNodes }: OnSelectionChangeParams) => {
      const ids = selNodes
        .filter((n) => n.type !== "junction")
        .map((n) => n.id);
      setSelectedIds((prev) => {
        if (prev.length === ids.length && prev.every((v, i) => v === ids[i])) {
          return prev;
        }
        return ids;
      });
      if (ids.length >= 1) {
        onSelectElement(ids[0]);
      }
    },
    [onSelectElement]
  );

  const handleNodeClick = useCallback(
    (ev: React.MouseEvent, node: AnySchematicNode) => {
      if (node.type === "junction") return;
      setSelectedEdge(null);
      if (node.type === "subcircuit") {
        setSelectedIds([node.id]);
        onSelectElement(null);
        return;
      }
      if (toolMode !== "probe" || !circuit) {
        if (!ev.shiftKey && !ev.ctrlKey && !ev.metaKey) {
          setSelectedIds([node.id]);
          onSelectElement(node.id);
        }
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

  const handleNodeDoubleClick = useCallback(
    (_: unknown, node: AnySchematicNode) => {
      if (node.type === "subcircuit") {
        onToggleSubcircuit(node.id);
        setSelectedIds([]);
      }
    },
    [onToggleSubcircuit]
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
      // Select edge so user can highlight, drag waypoint, rename net Label, or disconnect it
      onSelectElement(null);
      setSelectedIds([]);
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

  const hasCustomLayout =
    Object.keys(customPos).length > 0 ||
    Object.keys(circuit?.layout ?? {}).length > 0 ||
    Object.keys(circuit?.wireOffsets ?? {}).length > 0;

  const expandedGroups = (circuit?.groups ?? []).filter((g) => !g.collapsed);

  return (
    <div className={`canvas-wrap ${toolMode === "probe" ? "cursor-probe" : ""}`}>
      <ReactFlow
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        edgeTypes={edgeTypes}
        connectionMode={ConnectionMode.Loose}
        snapToGrid
        snapGrid={[gridSize, gridSize]}
        selectionOnDrag={boxSelect}
        panOnDrag={boxSelect ? [1, 2] : true}
        selectionMode={SelectionMode.Partial}
        multiSelectionKeyCode={["Meta", "Control", "Shift"]}
        onNodesChange={onNodesChange}
        onNodeDragStop={handleNodeDragStop}
        onSelectionDragStop={(_, selNodes) => {
          const batch: Record<string, { x: number; y: number }> = {};
          for (const n of selNodes) {
            if (!n.id.startsWith("__junc_")) {
              batch[n.id] = {
            x: Math.round(n.position.x / 8) * 8,
            y: Math.round(n.position.y / 8) * 8,
          };
            }
          }
          if (Object.keys(batch).length > 0) {
            onCommitPositions(batch);
            setCustomPos((prev) => {
              const next = { ...prev };
              for (const id of Object.keys(batch)) delete next[id];
              return next;
            });
          }
        }}
        onSelectionChange={handleSelectionChange}
        onNodeClick={handleNodeClick}
        onNodeDoubleClick={handleNodeDoubleClick}
        onEdgeClick={handleEdgeClick}
        onConnect={handleConnect}
        onPaneClick={() => {
          onSelectElement(null);
          setSelectedIds([]);
          setSelectedEdge(null);
          setShowGroupInput(false);
        }}
        fitView
        fitViewOptions={{ padding: 0.2 }}
        minZoom={0.35}
        maxZoom={2.2}
        proOptions={{ hideAttribution: true }}
      >
        <Background gap={gridSize} size={1} color="var(--dot)" />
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
            nodeColor={(n) =>
              n.type === "subcircuit"
                ? "var(--accent)"
                : (n.data as CircuitNodeData)?.isControl
                  ? "var(--ch2)"
                  : "var(--ch1)"
            }
            maskColor="color-mix(in srgb, var(--bg) 65%, transparent)"
          />
        )}
      </ReactFlow>

      {/* Compact CAD Action Toolbar (top-left/center) */}
      {toolMode === "select" && (
        <div className="cad-toolbar">
          <button
            type="button"
            className={`btn btn-xs ${boxSelect ? "primary" : ""}`}
            onClick={() => setBoxSelect((v) => !v)}
            title="切换框选模式（也可按住 Shift 拖拽多选，16px 栅格自动对齐）"
          >
            <BoxSelect size={12} /> {boxSelect ? "框选中" : "框选"}
          </button>
          <button
            type="button"
            className="btn btn-xs"
            onClick={() => {
              setCustomPos({});
              onResetLayout();
            }}
            title="智能自动排布与通道避障布线"
          >
            <RotateCcw size={12} /> 重排
          </button>
          <button
            type="button"
            className={`btn btn-xs numeric ${gridSize === 8 ? "primary" : ""}`}
            onClick={toggleGridSize}
            title={`切换网格吸附粒度：当前 ${gridSize}px（${gridSize === 16 ? "12pt 主网格" : "6pt 精细半网格"}）`}
          >
            <Grid3x3 size={11} /> {gridSize}px
          </button>

          {selectedElementIds.length > 0 && (
            <>
              <span className="cad-sep" />
              <span className="muted numeric" style={{ fontSize: 10.5 }}>
                已选 {selectedElementIds.length}
              </span>
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => onRotateElements(selectedElementIds, 90)}
                title="顺时针旋转 90° (快捷键 R)"
              >
                <RotateCw size={12} /> 旋转
              </button>
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => onFlipElements(selectedElementIds, "x")}
                title="水平镜像 (快捷键 X)"
              >
                <FlipHorizontal2 size={12} />
              </button>
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => onFlipElements(selectedElementIds, "y")}
                title="垂直镜像 (快捷键 Y)"
              >
                <FlipVertical2 size={12} />
              </button>
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => {
                  const snap = captureElementsForCopy(selectedElementIds);
                  if (snap) {
                    const newIds = onDuplicateElements(snap.elements, snap.layout);
                    if (newIds.length > 0) {
                      setSelectedIds(newIds);
                      onSelectElement(newIds[0]);
                    }
                  }
                }}
                title="复制一份 (Ctrl+D / Ctrl+C+V)"
              >
                <Copy size={12} /> 复制
              </button>
              {selectedElementIds.length >= 2 && (
                <>
                  <span className="cad-sep" />
                  <button
                    type="button"
                    className="btn btn-xs"
                    onClick={() => {
                      const posMap: Record<string, { x: number; y: number }> = {};
                      for (const n of nodes) posMap[n.id] = n.position;
                      onAlignElements(selectedElementIds, posMap, "left");
                    }}
                    title="左对齐 (16px 栅格)"
                  >
                    <AlignStartVertical size={12} />
                  </button>
                  <button
                    type="button"
                    className="btn btn-xs"
                    onClick={() => {
                      const posMap: Record<string, { x: number; y: number }> = {};
                      for (const n of nodes) posMap[n.id] = n.position;
                      onAlignElements(selectedElementIds, posMap, "top");
                    }}
                    title="顶对齐 (16px 栅格)"
                  >
                    <AlignStartHorizontal size={12} />
                  </button>
                  <button
                    type="button"
                    className="btn btn-xs"
                    onClick={() => {
                      const posMap: Record<string, { x: number; y: number }> = {};
                      for (const n of nodes) posMap[n.id] = n.position;
                      onAlignElements(selectedElementIds, posMap, "center-x");
                    }}
                    title="水平居中对齐"
                  >
                    <AlignCenterVertical size={12} />
                  </button>
                  <button
                    type="button"
                    className="btn btn-xs"
                    onClick={() => {
                      const posMap: Record<string, { x: number; y: number }> = {};
                      for (const n of nodes) posMap[n.id] = n.position;
                      onAlignElements(selectedElementIds, posMap, "center-y");
                    }}
                    title="垂直居中对齐"
                  >
                    <AlignCenterHorizontal size={12} />
                  </button>
                  {selectedElementIds.length >= 3 && (
                    <>
                      <button
                        type="button"
                        className="btn btn-xs"
                        onClick={() => {
                          const posMap: Record<string, { x: number; y: number }> = {};
                          for (const n of nodes) posMap[n.id] = n.position;
                          onAlignElements(selectedElementIds, posMap, "dist-x");
                        }}
                        title="水平等距分布"
                      >
                        <AlignHorizontalDistributeCenter size={12} />
                      </button>
                      <button
                        type="button"
                        className="btn btn-xs"
                        onClick={() => {
                          const posMap: Record<string, { x: number; y: number }> = {};
                          for (const n of nodes) posMap[n.id] = n.position;
                          onAlignElements(selectedElementIds, posMap, "dist-y");
                        }}
                        title="垂直等距分布"
                      >
                        <AlignVerticalDistributeCenter size={12} />
                      </button>
                    </>
                  )}
                  <span className="cad-sep" />
                  {showGroupInput ? (
                    <span className="btn-group">
                      <input
                        type="text"
                        className="input-xs"
                        style={{ width: 92 }}
                        placeholder="子电路名称"
                        value={groupNameDraft}
                        onChange={(e) => setGroupNameDraft(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === "Enter") {
                            onGroupSubcircuit(selectedElementIds, groupNameDraft || undefined);
                            setGroupNameDraft("");
                            setShowGroupInput(false);
                            setSelectedIds([]);
                          }
                        }}
                        autoFocus
                      />
                      <button
                        type="button"
                        className="btn btn-xs primary"
                        onClick={() => {
                          onGroupSubcircuit(selectedElementIds, groupNameDraft || undefined);
                          setGroupNameDraft("");
                          setShowGroupInput(false);
                          setSelectedIds([]);
                        }}
                      >
                        确定
                      </button>
                    </span>
                  ) : (
                    <button
                      type="button"
                      className="btn btn-xs primary"
                      onClick={() => {
                        setGroupNameDraft("");
                        setShowGroupInput(true);
                      }}
                      title="将选中的多个元件封装为可折叠层次化子电路模块"
                    >
                      <Layers size={12} /> 封装子电路
                    </button>
                  )}
                </>
              )}
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => {
                  onDeleteElements(selectedElementIds);
                  setSelectedIds([]);
                  onSelectElement(null);
                }}
                title="批量删除选中元件 (Delete)"
              >
                <Trash2 size={12} />
              </button>
            </>
          )}

          {selectedGroupId && (
            <>
              <span className="cad-sep" />
              <span className="muted numeric" style={{ fontSize: 10.5 }}>
                子电路 {selectedGroupId}
              </span>
              <button
                type="button"
                className="btn btn-xs primary"
                onClick={() => {
                  onToggleSubcircuit(selectedGroupId);
                  setSelectedIds([]);
                }}
                title="展开子电路内部原理图（或双击模块）"
              >
                <Maximize2 size={12} /> 展开
              </button>
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => onSaveSubcircuitMacro(selectedGroupId)}
                title="保存到左侧元件库 → 子电路库以便在任意图纸中复用"
              >
                <FolderArchive size={12} /> 存入库
              </button>
              <button
                type="button"
                className="btn btn-xs"
                onClick={() => {
                  onUngroupSubcircuit(selectedGroupId);
                  setSelectedIds([]);
                }}
                title="解散子电路封装，还原为独立器件"
              >
                <Ungroup size={12} /> 解散
              </button>
            </>
          )}

          {expandedGroups.length > 0 && selectedElementIds.length === 0 && !selectedGroupId && (
            <>
              <span className="cad-sep" />
              {expandedGroups.map((g) => (
                <button
                  key={g.id}
                  type="button"
                  className="btn btn-xs"
                  onClick={() => onToggleSubcircuit(g.id)}
                  title={`重新折叠子电路 ${g.name}`}
                >
                  <Layers size={11} /> 折叠 {g.name}
                </button>
              ))}
            </>
          )}
        </div>
      )}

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
          <span className="muted" style={{ fontSize: 10 }}>
            · 拖蓝点调走线
          </span>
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

      {hasCustomLayout && !viewSettings.showLegend && (
        <button
          type="button"
          className="btn btn-xs canvas-relayout-btn"
          onClick={() => {
            setCustomPos({});
            onResetLayout();
          }}
          title="清除手动排布与走线偏移，恢复标准垂直对齐布局"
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
          {hasCustomLayout && (
            <button
              type="button"
              className="btn btn-xs"
              onClick={() => {
                setCustomPos({});
                onResetLayout();
              }}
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
