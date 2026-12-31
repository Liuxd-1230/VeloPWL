import { useEffect, useMemo, useRef, useState } from "react";
import { Background, Controls, ReactFlow, useReactFlow } from "@xyflow/react";
import { X } from "lucide-react";
import { CircuitNode, JunctionNode, SubcircuitNode } from "./CircuitNode";
import { OrthogonalEdge } from "./OrthogonalEdge";
import { RegionLayer } from "./RegionLayer";
import { buildCircuitGraph, elementBoundingBox, type CircuitNodeData } from "../lib/circuitLayout";
import { fitRegions } from "../lib/regions";
import type { reviewDraft } from "../lib/agentDraft";

const nodeTypes = {circuit:CircuitNode, junction:JunctionNode, subcircuit:SubcircuitNode};
const edgeTypes = {orthogonal:OrthogonalEdge};

type Bounds = {x:number;y:number;width:number;height:number};

function CompareView({bounds}:{bounds:Bounds}) {
  const {fitBounds} = useReactFlow();
  const marker = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    const container = marker.current?.closest(".canvas-wrap");
    if (!container) return;
    const observer = new ResizeObserver(() => { void fitBounds(bounds,{padding:0.16}); });
    observer.observe(container);
    return () => observer.disconnect();
  },[fitBounds,bounds]);
  return <>
    <span ref={marker} hidden />
    <Controls showInteractive={false} onFitView={() => void fitBounds(bounds,{padding:0.16})}/>
  </>;
}

export function DraftPreview({review, close, apply}: {
  review:ReturnType<typeof reviewDraft>; close:()=>void; apply:()=>void;
}) {
  const ref = useRef<HTMLDialogElement>(null);
  const [ready,setReady] = useState(false);
  const [original, setOriginal] = useState(false);
  useEffect(() => {
    const dialog = ref.current!;
    dialog.showModal();
    setReady(true);
    return () => dialog.close();
  }, []);
  const before = useMemo(() => buildCircuitGraph(review.before, {}, null, null, "select",
    new Set(), null, true, false, false, null), [review]);
  const graph = original ? before : review.graph;
  const priorFrames = useMemo(() => fitRegions(review.before.regions ?? [], before.nodes).frames, [review,before]);
  const frames = original ? priorFrames : review.frames;
  const bounds = useMemo(() => {
    const parts = [...before.nodes, ...review.graph.nodes].map(n => n.type === "circuit"
      ? elementBoundingBox(n.id,n.position,n.data as CircuitNodeData)
      : {...n.position, w:n.type === "junction" ? 8 : 160, h:n.type === "junction" ? 8 : 80});
    const boxes = [...parts, ...priorFrames, ...review.frames];
    if (!boxes.length) return {x:0,y:0,width:600,height:400};
    const x = Math.min(...boxes.map(b => b.x));
    const y = Math.min(...boxes.map(b => b.y));
    return {x,y,width:Math.max(...boxes.map(b => b.x+b.w))-x,height:Math.max(...boxes.map(b => b.y+b.h))-y};
  }, [before,review,priorFrames]);
  const nodes = useMemo(() => {
    const old = new Map(before.nodes.map(n => [n.id,n]));
    return graph.nodes.map(n => {
      const prior = old.get(n.id);
      const moved = !prior || prior.position.x !== n.position.x || prior.position.y !== n.position.y;
      const conflict = n.type !== "junction" && review.problemIds.has(n.id);
      return {...n, draggable:false, connectable:false, selectable:false,
        className:original || n.type === "junction" ? n.className : conflict ? "draft-conflict" : moved ? "draft-moved" : n.className};
    });
  }, [before,graph,review,original]);
  return <dialog ref={ref} className="modal-dialog modal-wide draft-compare" aria-label="对照图纸"
    onCancel={e => { e.preventDefault(); close(); }} onKeyDown={e => e.stopPropagation()}>
    <div className="modal-head">
      <div className="seg seg-sm">
        <button aria-pressed={original} className={original ? "active" : ""} onClick={() => setOriginal(true)}>原图</button>
        <button aria-pressed={!original} className={!original ? "active" : ""} onClick={() => setOriginal(false)}>草稿</button>
      </div>
      <button className="icon-btn" aria-label="关闭对照" onClick={close}><X size={16}/></button>
    </div>
    <div className="canvas-wrap">
      {ready && <ReactFlow nodes={nodes} edges={graph.edges} nodeTypes={nodeTypes} edgeTypes={edgeTypes}
        nodesDraggable={false} nodesConnectable={false} elementsSelectable={false}
        nodesFocusable={false} edgesFocusable={false} deleteKeyCode={null} fitView minZoom={0.05}
        fitViewOptions={{padding:0.24}} proOptions={{hideAttribution:true}}>
        <Background gap={16} color="var(--dot)" />
        <RegionLayer frames={frames}/>
        <CompareView bounds={bounds}/>
      </ReactFlow>}
    </div>
    <footer>
      <span className={!original && review.blocked ? "region-warning" : ""}>
        {original ? "原图" : review.reason ?? review.changes.join("、")}
      </span>
      {review.blocked || original ? <button className="btn" onClick={close}>返回</button>
        : <button className="btn primary" onClick={apply}>应用草稿</button>}
    </footer>
  </dialog>;
}
