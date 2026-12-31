import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Background,
  ConnectionMode,
  Controls,
  ControlButton,
  getViewportForBounds,
  MiniMap,
  ReactFlow,
  SelectionMode,
  applyNodeChanges,
  useReactFlow,
  type Connection,
  type Edge,
  type NodeChange,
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
  Pin, PinOff,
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
import { RegionLayer } from "./RegionLayer";
import { fitRegions, suggestRegions, type RegionFrame } from "../lib/regions";
import { OrthogonalEdge } from "./OrthogonalEdge";

const nodeTypes = { circuit: CircuitNode, junction: JunctionNode, subcircuit: SubcircuitNode };
const edgeTypes = { orthogonal: OrthogonalEdge };

// Keep labels clear of the floating edit tools and reserve space for zoom controls.
const fitPadding = { top: "62px", bottom: "26px", left: "56px", right: "24px" } as const;

function AutoFitOnCircuitChange({ signature, frames }: { signature: string; frames: RegionFrame[] }) {
  const { fitView, getNodes, getNodesBounds, setViewport } = useReactFlow();
  const latest = useRef(frames);
  latest.current = frames;
  const anchor = useRef<HTMLSpanElement>(null);
  const fit = useCallback((duration: number) => {
    const container = anchor.current?.closest(".canvas-wrap");
    const boxes = latest.current;
    if (!container || !boxes.length) return fitView({padding:fitPadding,duration});
    const b = getNodesBounds(getNodes());
    const x = Math.min(b.x, ...boxes.map(f => f.x));
    const y = Math.min(b.y, ...boxes.map(f => f.y));
    const width = Math.max(b.x+b.width, ...boxes.map(f => f.x+f.w)) - x;
    const height = Math.max(b.y+b.height, ...boxes.map(f => f.y+f.h)) - y;
    return setViewport(getViewportForBounds({x,y,width,height}, container.clientWidth,
      container.clientHeight, 0.18, 2.2, fitPadding), {duration});
  }, [fitView, getNodes, getNodesBounds, setViewport]);
  useEffect(() => {
    const container = anchor.current?.closest(".canvas-wrap");
    if (!container) return;
    let timer = 0;
    const observer = new ResizeObserver(() => {
      clearTimeout(timer);
      timer = window.setTimeout(() => void fit(0), 120);
    });
    observer.observe(container);
    return () => { clearTimeout(timer); observer.disconnect(); };
  }, [fit]);
  useEffect(() => {
    if (!signature) return;
    const t = window.setTimeout(() => {
      void fit(matchMedia("(prefers-reduced-motion: reduce)").matches ? 0 : 180);
    }, 30);
    return () => window.clearTimeout(t);
  }, [signature, fit]);
  return <>
    <span ref={anchor} hidden />
    <Controls position="bottom-left" showInteractive={false} showFitView={false}>
      <ControlButton title="适应画布" aria-label="Fit View" onClick={() => void fit(0)}>
        <Maximize2 size={13} style={{fill:"none"}} />
      </ControlButton>
    </Controls>
  </>;
}

interface SchematicCanvasProps {
  onPlace: (kind: string, point: { x: number; y: number }) => void;
  circuit: CircuitIR | null;
  overrides: Record<string, number>;
  selectedId: string | null;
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
  onDisconnectEdge: (targetId: string, netName: string, pin: string) => void;
  onRenameNetLabel: (oldNet: string, newNet: string) => void;
  onCommitPositions: (positions: Record<string, { x: number; y: number }>) => void;
  onSetRegions: (regions: NonNullable<CircuitIR["regions"]>) => void;
  onPinLayout: (layout: NonNullable<CircuitIR["layout"]>) => void;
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
  onPlace,
  circuit,
  overrides,
  selectedId,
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
  onSetRegions,
  onPinLayout,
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
  const project = useRef<ReturnType<typeof useReactFlow>["screenToFlowPosition"] | null>(null);
  const [customPos, setCustomPos] = useState<Record<string, { x: number; y: number }>>({});
  const [boxSelect, setBoxSelect] = useState(false);
  const [gridSize, setGridSize] = useState<8 | 16>(() => {
    try {
      return localStorage.getItem("velopwl.gridSize") === "8" ? 8 : 16;
    } catch {
      return 16;
    }
  });
  const toggleGridSize = useCallback(() => {
    setGridSize((g) => {
      const next: 8 | 16 = g === 16 ? 8 : 16;
      try {
        localStorage.setItem("velopwl.gridSize", String(next));
      } catch {
        // ignore
      }
      return next;
    });
  }, []);
  const [selectedIds, setSelectedIds] = useState<string[]>([]);
  const [selectedEdge, setSelectedEdge] = useState<{
    id: string;
    targetId: string;
    pin: string;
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
  const topologySig = JSON.stringify(circuit?.elements.map(el => el.id));
  useEffect(() => {
    setCustomPos({});
    setSelectedEdge(null);
    setShowGroupInput(false);
  }, [circuitNameSig, layoutSig, topologySig]);

  // Layout edits keep the selection. Only discard IDs that no longer exist.
  useEffect(() => {
    const valid = new Set([...circuit?.elements ?? [], ...circuit?.groups ?? []].map(e => e.id));
    setSelectedIds(prev => prev.every(id => valid.has(id)) ? prev : prev.filter(id => valid.has(id)));
    if (selectedId && !valid.has(selectedId)) onSelectElement(null);
  }, [circuit, selectedId, onSelectElement]);

  useEffect(() => {
    if (!selectedId) {
      setSelectedIds(prev => prev.length ? [] : prev);
    } else {
      setSelectedIds(prev => prev.includes(selectedId) ? prev : [selectedId]);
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
        onWireOffsetChange,
        new Set(selectedIds)
      ),
    [
      circuit,
      overrides,
      selectedId,
      selectedEdge?.id,
      selectedIds,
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
  const allPinned = selectedElementIds.every(id => circuit?.layout?.[id]?.pinned);
  const togglePinned = () => {
    const layout = {...circuit?.layout};
    for (const n of computedNodes) {
      if (!selectedElementIds.includes(n.id)) continue;
      layout[n.id] = {...layout[n.id], ...n.position, pinned:!allPinned || undefined};
    }
    onPinLayout(layout);
  };
  const [regionOpen, setRegionOpen] = useState(false);
  const [regionName, setRegionName] = useState("");
  const [regionError, setRegionError] = useState("");
  const regions = circuit?.regions ?? [];
  const {frames, hidden} = useMemo(() => fitRegions(circuit?.regions ?? [], computedNodes),
    [circuit?.regions, computedNodes]);
  const addRegion = () => {
    const name = regionName.trim();
    if (!name || !selectedElementIds.length) return;
    const next = [...regions, {id: crypto.randomUUID(), name, members:selectedElementIds}];
    if (next.length > 64 || fitRegions(next, computedNodes).hidden.length > hidden.length) {
      setRegionError("分区边界冲突，请完整包含已有分区或留出间距");
      return;
    }
    onSetRegions(next);
    setRegionName("");
    setRegionError("");
    setRegionOpen(false);
  };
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
    setNodes(computedNodes);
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
        if (n.type === "junction") continue;
        // Include automatic placements when searching for space for the copied group.
        const prev = circuit.layout?.[n.id] ?? {};
        lay[n.id] = { ...prev, x: n.position.x, y: n.position.y };
      }
      return { elements: els, layout: lay };
    },
    [circuit, nodes]
  );

  // CAD Keyboard Shortcuts: R rotate, X/Y mirror, Ctrl+C/V copy/paste, Ctrl+D duplicate, Delete batch remove
  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      const target = ev.target as HTMLElement | null;
      if (ev.isComposing || ev.defaultPrevented || target?.isContentEditable || document.querySelector("dialog[open]")) return;
      const tag = target?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") return;
      if (target?.closest?.(".uplot-host")) return;
      if (ev.key.startsWith("Arrow") && target?.closest?.(".wire-waypoint-handle")) return;
      if (document.querySelector(".doc-popover, .more-menu")) return;

      const key = ev.key.toLowerCase();
      if (key === "escape") {
        setRegionOpen(false);
        setSelectedEdge(null);
        setSelectedIds([]);
        onSelectElement(null);
        return;
      }
      if (toolMode !== "select") return;
      if (ev.repeat && !key.startsWith("arrow")) return;
      if (key === "g" && !ev.ctrlKey && !ev.metaKey && !ev.altKey) {
        ev.preventDefault();
        toggleGridSize();
        return;
      }
      if (target?.closest(".react-flow__node, .react-flow__nodesselection") &&
          selectedIds.length && !ev.ctrlKey && !ev.metaKey && !ev.altKey && key.startsWith("arrow")) {
        ev.preventDefault();
        ev.stopPropagation();
        const step = gridSize * (ev.shiftKey ? 4 : 1);
        const dx = key === "arrowright" ? step : key === "arrowleft" ? -step : 0;
        const dy = key === "arrowdown" ? step : key === "arrowup" ? -step : 0;
        onCommitPositions(Object.fromEntries(nodes.filter(n => selectedIds.includes(n.id))
          .map(n => [n.id, { x: n.position.x + dx, y: n.position.y + dy }])));
        return;
      }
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
          if (!selectedEdge.pin) return;
          onDisconnectEdge(selectedEdge.targetId, selectedEdge.netName, selectedEdge.pin);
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
    selectedEdge, toggleGridSize,
    nodes, selectedIds, gridSize, onCommitPositions, toolMode,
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
    // Only user selection changes update the inspector. Mirroring rendered
    // selection back into props would loop during a rename or undo.
    const selection = changes.filter(c => c.type === "select");
    if (selection.length) {
      const ids = new Set(selectedIds);
      for (const c of selection) {
        if (c.id.startsWith("__junc_")) continue;
        if (c.selected) ids.add(c.id);
        else ids.delete(c.id);
      }
      const next = [...ids];
      setSelectedIds(next);
      onSelectElement(next[0] ?? null);
      if (next.length) setSelectedEdge(null);
    }
    for (const c of changes) {
      if (c.type === "position" && c.position && !c.id.startsWith("__junc_")) {
        const pos = c.position;
        setCustomPos((prev) => ({ ...prev, [c.id]: pos }));
      }
    }
  }, [selectedIds, onSelectElement]);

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

  const handleNodeClick = useCallback(
    (ev: React.MouseEvent, node: AnySchematicNode) => {
      if (node.type === "junction") return;
      setSelectedEdge(null);
      if (node.type === "subcircuit") {
        setSelectedIds([node.id]);
        onSelectElement(node.id);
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
        if (/^i\(.+\)$/.test(d.netName)) {
          onProbeTrigger(d.netName);
        } else if (d.edgeKind === "signal") {
          onProbeTrigger(`s(${d.netName})`);
        } else {
          onProbeTrigger(`v(${d.netName})`);
        }
        return;
      }
      // Select edge so user can highlight, drag waypoint, rename net Label, or disconnect it
      onSelectElement(null);
      setSelectedIds([]);
      const useTarget = edge.targetHandle?.startsWith("pin:");
      const handle = useTarget ? edge.targetHandle : edge.sourceHandle;
      const pin = handle?.startsWith("pin:") ? handle.slice(4).replace(/-tgt$/, "") : "";
      setSelectedEdge({ id: edge.id, targetId: useTarget ? edge.target : edge.source, pin, netName: d.netName });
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

  const expandedGroups = (circuit?.groups ?? []).filter((g) => !g.collapsed);

  return (
    <div className={`canvas-wrap ${toolMode === "probe" ? "cursor-probe" : ""}`}>
      <ReactFlow
        onInit={flow => { project.current = flow.screenToFlowPosition; }}
        onDragOver={e => {
          if (e.dataTransfer.types.includes("application/x-velopwl-part")) {
            e.preventDefault();
            e.dataTransfer.dropEffect = "copy";
          }
        }}
        onDrop={e => {
          const kind = e.dataTransfer.getData("application/x-velopwl-part");
          if (!kind || !project.current) return;
          e.preventDefault();
          const point = project.current({ x: e.clientX, y: e.clientY });
          onPlace(kind, { x: Math.round((point.x - 48) / gridSize) * gridSize,
            y: Math.round((point.y - 32) / gridSize) * gridSize });
        }}
        nodes={nodes}
        edges={edges}
        nodeTypes={nodeTypes}
        edgeTypes={edgeTypes}
        connectionMode={ConnectionMode.Loose}
        deleteKeyCode={null}
        snapToGrid
        snapGrid={[gridSize, gridSize]}
        selectionOnDrag={boxSelect}
        panOnDrag={boxSelect ? [1, 2] : true}
        selectionMode={SelectionMode.Partial}
        multiSelectionKeyCode={["Meta", "Control", "Shift"]}
        onNodesChange={onNodesChange}
        onNodeDragStop={handleNodeDragStop}
        onSelectionDragStop={(event, selNodes) => { if (selNodes.length) handleNodeDragStop(event, selNodes[0], selNodes); }}
        onNodeClick={handleNodeClick}
        onNodeDoubleClick={handleNodeDoubleClick}
        onEdgeClick={handleEdgeClick}
        nodesDraggable={toolMode === "select"}
        nodesConnectable={toolMode === "select"}
        onConnect={toolMode === "select" ? handleConnect : undefined}
        onPaneClick={() => {
          onSelectElement(null);
          setSelectedIds([]);
          setSelectedEdge(null);
          setShowGroupInput(false);
        }}
        fitView
        fitViewOptions={{ padding: fitPadding }}
        minZoom={0.18}
        maxZoom={2.2}
        proOptions={{ hideAttribution: true }}
      >
        {frames.length > 0 && <RegionLayer frames={frames} />}
        <Background gap={gridSize} size={1} color="var(--dot)" />
        <AutoFitOnCircuitChange frames={frames}
          signature={JSON.stringify([circuitNameSig, circuit?.elements.map(el => el.id), circuit?.regions])} />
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
      {toolMode === "select" && !selectedEdge && (
        <div className="cad-toolbar">
          <button
            type="button"
            className={`btn btn-xs ${boxSelect ? "primary" : ""}`}
            onClick={() => setBoxSelect((v) => !v)}
            aria-pressed={boxSelect}
            title="切换框选模式，也可按住 Shift 拖拽多选"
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
            title="按连接重排，保留固定位置并重置走线（可撤销）"
          >
            <RotateCcw size={12} /> 重排
          </button>
          <button
            type="button"
            className={`btn btn-xs numeric ${gridSize === 8 ? "primary" : ""}`}
            onClick={toggleGridSize}
            title={`切换至 ${gridSize === 16 ? 8 : 16} px 网格 (G)`}
          >
            <Grid3x3 size={11} /> {gridSize}px
          </button>

          <button type="button" className={`btn btn-xs ${regionOpen ? "primary" : ""}`}
            aria-expanded={regionOpen} title="按功能自动分区，或框选元件后命名分区"
            onClick={() => { setRegionOpen(!regionOpen); setRegionError(""); }}>
            <Layers size={12} /> 分区{regions.length ? ` · ${frames.length}` : ""}
          </button>
          {hidden.length > 0 && <span className="region-warning" role="status"
            title={hidden.join("、")}>边界冲突或元件折叠，已隐藏 {hidden.length} 区</span>}
          {regionOpen && <div className="region-tools">
            <button type="button" className="btn btn-xs" disabled={!circuit?.elements.length}
              title="根据元件功能替换分区，可撤销"
              onClick={() => { onSetRegions(suggestRegions(computedNodes)); setRegionOpen(false); }}>自动分区</button>
            {selectedElementIds.length ? <>
              <input aria-label="分区名称" maxLength={32} placeholder="分区名称" value={regionName}
                onChange={e => setRegionName(e.target.value)}
                onKeyDown={e => {
                  if (e.nativeEvent.isComposing) return;
                  if (e.key === "Enter") addRegion();
                  if (e.key === "Escape") setRegionOpen(false);
                }} />
              <button type="button" className="btn btn-xs" disabled={!regionName.trim()}
                onClick={addRegion}>新建分区</button>
            </> : <span className="muted">框选元件可自定义</span>}
            {regions.length > 0 && <>
              <select value="" aria-label="移除指定分区" onChange={e => {
                onSetRegions(regions.filter(r => r.id !== e.target.value));
                setRegionError("");
              }}>
                <option value="" disabled>移除分区…</option>
                {regions.map(r => <option key={r.id} value={r.id}>{r.name}</option>)}
              </select>
              <button type="button" className="btn btn-xs" onClick={() => {
                onSetRegions([]); setRegionOpen(false);
              }}>清除分区</button>
            </>}
            {regionError && <span className="region-warning" role="alert">{regionError}</span>}
          </div>}

          {selectedElementIds.length > 0 && (
            <>
              <span className="cad-sep" />
              <span className="muted numeric" style={{ fontSize: 10.5 }}>
                已选 {selectedElementIds.length}
              </span>
              <button className="btn btn-xs" type="button" onClick={togglePinned}
                aria-label={allPinned ? "取消固定位置" : "固定位置"} aria-pressed={allPinned}
                title={allPinned ? "允许自动布局移动" : "重排和 AI 布局时固定位置，仍可手动拖动"}>
                {allPinned ? <PinOff size={13}/> : <Pin size={13}/>}
              </button>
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
        <div className="edge-action-bar" role="group" aria-label="编辑导线">
          <span className="muted">网络</span>
          <input
            type="text"
            className="input-xs numeric"
            style={{ width: 92 }}
            aria-label="网络名称"
            value={netLabelDraft}
            onChange={(e) => setNetLabelDraft(e.target.value)}
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (e.key === "Escape") {
                e.stopPropagation();
                setSelectedEdge(null);
                return;
              }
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
            重命名
          </button>
          <button
            type="button"
            className="btn btn-xs"
            disabled={!selectedEdge.pin}
            title={selectedEdge.pin ? `断开 ${selectedEdge.targetId} 的 ${selectedEdge.pin} 引脚` : "请选择连接元件引脚的分支"}
            onClick={() => {
              onDisconnectEdge(selectedEdge.targetId, selectedEdge.netName, selectedEdge.pin);
              setSelectedEdge(null);
            }}
          >
            <Scissors size={12} /> {selectedEdge.pin ? "断开" : "主干线"}
          </button>
          <button type="button" className="icon-btn" aria-label="结束编辑导线" title="结束编辑导线 (Esc)" onClick={() => setSelectedEdge(null)}>×</button>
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



      {viewSettings.showLegend && (
        <div className="canvas-legend">
          <span className="legend-chip">
            <span className="dot pwr" /> 功率级
          </span>
          <span className="legend-chip">
            <span className="dot ctrl" /> 控制环路
          </span>

        </div>
      )}
    </div>
  );
}
