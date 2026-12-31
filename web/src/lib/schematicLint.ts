import { Position } from "@xyflow/react";
import { computeOrthogonalWaypoints, type RouteBox } from "./autoRouter";
import {
  buildCircuitGraph,
  elementBoundingBox,
  pinWorldPos,
  SCH_GRID,
  type AnySchematicNode,
  type CircuitNodeData,
} from "./circuitLayout";
import { handleExists } from "./schematicHandles";
import type { CircuitIR } from "../types";

export interface LintIssue {
  code: string;
  ids?: string[];
  message: string;
}

export interface SchematicLintReport {
  issues: LintIssue[];
  overlaps: number;
  penetrations: number;
  offGrid: number;
  crossings: number;
  bends: number;
  wireLength: number;
  aspect: number;
  pass: boolean;
}

const SIDE_TO_POS: Record<string, Position> = {
  left: Position.Left,
  right: Position.Right,
  top: Position.Top,
  bottom: Position.Bottom,
};

function boxesOverlap(a: RouteBox, b: RouteBox, pad = 0): boolean {
  return a.x < b.x + b.w - pad && a.x + a.w > b.x + pad && a.y < b.y + b.h - pad && a.y + a.h > b.y + pad;
}

function onGrid(v: number): boolean {
  return Math.abs(v / SCH_GRID - Math.round(v / SCH_GRID)) < 1e-6;
}

function segmentHitsBox(
  x1: number,
  y1: number,
  x2: number,
  y2: number,
  b: RouteBox,
  inset = 3
): boolean {
  const bx1 = b.x + inset;
  const by1 = b.y + inset;
  const bx2 = b.x + b.w - inset;
  const by2 = b.y + b.h - inset;
  if (bx2 <= bx1 || by2 <= by1) return false;
  if (Math.abs(y1 - y2) < 1.5) {
    const lo = Math.min(x1, x2);
    const hi = Math.max(x1, x2);
    return y1 > by1 && y1 < by2 && hi > bx1 && lo < bx2;
  }
  if (Math.abs(x1 - x2) < 1.5) {
    const lo = Math.min(y1, y2);
    const hi = Math.max(y1, y2);
    return x1 > bx1 && x1 < bx2 && hi > by1 && lo < by2;
  }
  return false;
}

export function lintCircuitSchematic(circuit: CircuitIR, label = circuit.meta?.name ?? "circuit", customPositions?: Record<string,{x:number;y:number}>): SchematicLintReport {
  const graph = buildCircuitGraph(
    circuit,
    {},
    null,
    null,
    "select",
    new Set(),
    null,
    true,
    false,
    false,
    null,
    customPositions
  );
  const issues: LintIssue[] = [];
  const nodeById = new Map(graph.nodes.map((n) => [n.id, n]));
  const boxes: RouteBox[] = graph.nodes
    .filter((n) => n.type === "circuit" || n.type === "subcircuit")
    .map((n) => {
      if (n.type === "subcircuit") return { id: n.id, x: n.position.x, y: n.position.y, w: 160, h: 80 };
      return elementBoundingBox(n.id, n.position, n.data as CircuitNodeData);
    });

  let overlaps = 0;
  for (let i = 0; i < boxes.length; i++) {
    for (let j = i + 1; j < boxes.length; j++) {
      if (boxesOverlap(boxes[i], boxes[j], 1)) {
        overlaps += 1;
        issues.push({
          code: "overlap", ids:[boxes[i].id, boxes[j].id],
          message: `${label}: ${boxes[i].id} overlaps ${boxes[j].id}`,
        });
      }
    }
  }

  let offGrid = 0;
  for (const n of graph.nodes) {
    if (!onGrid(n.position.x) || !onGrid(n.position.y)) {
      offGrid += 1;
      issues.push({ code: "off-grid-node", message: `${label}: node ${n.id} at (${n.position.x},${n.position.y})` });
    }
  }

  let penetrations = 0;
  let crossings = 0;
  let bends = 0;
  const segs: Array<{ x1: number; y1: number; x2: number; y2: number; net: string }> = [];

  for (const edge of graph.edges) {
    const src = nodeById.get(edge.source);
    const dst = nodeById.get(edge.target);
    if (!src || !dst) {
      issues.push({ code: "missing-endpoint", message: `${label}: edge ${edge.id} missing endpoint` });
      continue;
    }
    if (!handleExists(src, edge.sourceHandle, "source")) {
      issues.push({
        code: "handle-type",
        message: `${label}: ${edge.id} sourceHandle ${edge.sourceHandle} is not a source handle on ${edge.source}`,
      });
    }
    if (!handleExists(dst, edge.targetHandle, "target")) {
      issues.push({
        code: "handle-type",
        message: `${label}: ${edge.id} targetHandle ${edge.targetHandle} is not a target handle on ${edge.target}`,
      });
    }
    const sp = pinWorldPos(src, edge.sourceHandle);
    const tp = pinWorldPos(dst, edge.targetHandle);
    if (!onGrid(sp.x) || !onGrid(sp.y) || !onGrid(tp.x) || !onGrid(tp.y)) {
      offGrid += 1;
      issues.push({
        code: "off-grid-pin",
        message: `${label}: pins of ${edge.id} at (${sp.x},${sp.y}) -> (${tp.x},${tp.y})`,
      });
    }
    const geom = computeOrthogonalWaypoints(
      sp.x,
      sp.y,
      tp.x,
      tp.y,
      SIDE_TO_POS[sp.side],
      SIDE_TO_POS[tp.side],
      edge.source,
      edge.target,
      edge.data?.wireOffset ?? 0,
      (edge.data?.obstacles as RouteBox[]) ?? boxes,
      edge.data?.corridorY, edge.data?.sourceStub
    );
    bends += Math.max(0, geom.pts.length - 2);
    for (let i = 0; i < geom.pts.length - 1; i++) {
      const a = geom.pts[i];
      const b = geom.pts[i + 1];
      if (Math.abs(a.x - b.x) > 1.5 && Math.abs(a.y - b.y) > 1.5) {
        issues.push({ code: "non-ortho", message: `${label}: ${edge.id} has a non-orthogonal segment` });
      }
      if (!onGrid(a.x) || !onGrid(a.y) || !onGrid(b.x) || !onGrid(b.y)) {
        offGrid += 1;
        issues.push({
          code: "off-grid-wire",
          message: `${label}: ${edge.id} segment (${a.x},${a.y})-(${b.x},${b.y})`,
        });
      }
      segs.push({ x1: a.x, y1: a.y, x2: b.x, y2: b.y, net: String(edge.data?.netName ?? edge.id) });
      for (const box of boxes) {
        if (box.id === edge.source || box.id === edge.target) continue;
        if (segmentHitsBox(a.x, a.y, b.x, b.y, box)) {
          penetrations += 1;
          issues.push({
            code: "wire-through-body", ids:[box.id, edge.source, edge.target],
            message: `${label}: ${edge.id} (${edge.data?.netName}) penetrates ${box.id}`,
          });
        }
      }
    }
  }

  for (let i = 0; i < segs.length; i++) {
    for (let j = i + 1; j < segs.length; j++) {
      const a = segs[i];
      const b = segs[j];
      if (a.net === b.net) continue;
      const aH = Math.abs(a.y1 - a.y2) < 1.5;
      const bH = Math.abs(b.y1 - b.y2) < 1.5;
      if (aH === bH) continue;
      const h = aH ? a : b;
      const v = aH ? b : a;
      const hx1 = Math.min(h.x1, h.x2);
      const hx2 = Math.max(h.x1, h.x2);
      const vy1 = Math.min(v.y1, v.y2);
      const vy2 = Math.max(v.y1, v.y2);
      if (v.x1 > hx1 + 1 && v.x1 < hx2 - 1 && h.y1 > vy1 + 1 && h.y1 < vy2 - 1) crossings += 1;
    }
  }

  const xs = boxes.map((b) => b.x);
  const ys = boxes.map((b) => b.y);
  const xe = boxes.map((b) => b.x + b.w);
  const ye = boxes.map((b) => b.y + b.h);
  const width = Math.max(1, Math.max(...xe) - Math.min(...xs));
  const height = Math.max(1, Math.max(...ye) - Math.min(...ys));
  const aspect = width / height;
  if (boxes.length >= 4 && (aspect < 0.7 || aspect > 3.4)) {
    issues.push({ code: "aspect", message: `${label}: aspect ratio ${aspect.toFixed(2)} outside 0.7–3.4` });
  }
  if (crossings > Math.max(18, graph.edges.length)) {
    issues.push({ code: "crossings", message: `${label}: ${crossings} cross-net crossings` });
  }

  const hard = issues.filter((i) => i.code !== "aspect");
  const handleMismatches = issues.filter((i) => i.code === "handle-type").length;
  return {
    issues,
    overlaps,
    penetrations,
    offGrid,
    crossings,
    bends,
    wireLength: segs.reduce((sum,s) => sum + Math.abs(s.x2-s.x1) + Math.abs(s.y2-s.y1),0),
    aspect,
    pass: hard.length === 0 && overlaps === 0 && penetrations === 0 && offGrid === 0 && handleMismatches === 0,
  };
}

export function collectGraphWireYs(
  circuit: CircuitIR,
  customPositions?: Record<string, { x: number; y: number }>
): Map<string, number[]> {
  const graph = buildCircuitGraph(
    circuit,
    {},
    null,
    null,
    "select",
    new Set(),
    null,
    true,
    false,
    false,
    null,
    customPositions
  );
  const nodeById = new Map<string, AnySchematicNode>(graph.nodes.map((n) => [n.id, n]));
  const out = new Map<string, number[]>();
  for (const edge of graph.edges) {
    const src = nodeById.get(edge.source);
    const dst = nodeById.get(edge.target);
    if (!src || !dst) continue;
    const sp = pinWorldPos(src, edge.sourceHandle);
    const tp = pinWorldPos(dst, edge.targetHandle);
    const geom = computeOrthogonalWaypoints(
      sp.x,
      sp.y,
      tp.x,
      tp.y,
      SIDE_TO_POS[sp.side],
      SIDE_TO_POS[tp.side],
      edge.source,
      edge.target,
      0,
      (edge.data?.obstacles as RouteBox[]) ?? [],
      edge.data?.corridorY, edge.data?.sourceStub
    );
    out.set(
      edge.id,
      geom.pts.map((p) => p.y)
    );
  }
  return out;
}
