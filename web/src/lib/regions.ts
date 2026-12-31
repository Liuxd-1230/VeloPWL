import type { SchematicRegion } from "../types";
import { elementBoundingBox, isControlElement, type AnySchematicNode, type CircuitNodeData } from "./circuitLayout";
import type { RouteBox } from "./autoRouter";

export interface RegionFrame extends RouteBox {
  region: SchematicRegion;
  tone: string;
}

export function suggestRegions(nodes: AnySchematicNode[]): SchematicRegion[] {
  const groups = new Map<string, string[]>();
  for (const n of nodes) {
    if (n.type !== "circuit") continue;
    const el = (n.data as CircuitNodeData).element;
    const name = ["ac_source", "bode_probe"].includes(el.kind) ? "环路测量"
      : isControlElement(el) ? "反馈控制" : "功率级";
    const ids = groups.get(name) ?? [];
    ids.push(n.id);
    groups.set(name, ids);
  }
  return Array.from(groups, ([name, members], i) => ({id:"region-"+i, name, members}));
}

function intersects(a: RouteBox, b: RouteBox) {
  return a.x < b.x + b.w + 8 && b.x < a.x + a.w + 8 &&
    a.y < b.y + b.h + 8 && b.y < a.y + a.h + 8;
}

// Fit children first. Their header and padding become part of the parent's
// bounds. Never paint a partial intersection, even during a drag preview.
export function fitRegions(regions: SchematicRegion[], nodes: AnySchematicNode[]) {
  const boxes = new Map(nodes.filter(n => n.type === "circuit").map(n =>
    [n.id, elementBoundingBox(n.id, n.position, n.data as CircuitNodeData)]));
  const probeIds = new Set(nodes.filter(n => n.type === "circuit" &&
    (n.data as CircuitNodeData).element.kind === "bode_probe").map(n => n.id));
  const frames: RegionFrame[] = [];
  const hidden: string[] = [];
  const conflicts: {id:string; name:string; reason:string; with?:string}[] = [];
  const sorted = regions.slice(0, 64).filter(r => r && Array.isArray(r.members) &&
    typeof r.name === "string" && typeof r.id === "string").sort((a,b) => a.members.length-b.members.length);
  for (const region of sorted) {
    const ids = new Set(region.members);
    const parts = region.members.flatMap(id => boxes.get(id) ?? []);
    if (!parts.length || parts.length !== ids.size || frames.some(f => f.id === region.id)) {
      hidden.push(region.name);
      conflicts.push({id:region.id, name:region.name, reason:frames.some(f => f.id === region.id)
        ? "分区编号重复" : "成员缺失、重复或已折叠"});
      continue;
    }
    const children = frames.filter(f => f.region.members.length < ids.size &&
      f.region.members.every(id => ids.has(id)));
    const contents = [...parts, ...children];
    const padX = region.members.some(id => probeIds.has(id)) ? 56 : 12;
    const x = Math.min(...contents.map(b => b.x)) - padX;
    const y = Math.min(...contents.map(b => b.y)) - 40;
    const w = Math.max(...contents.map(b => b.x+b.w)) + padX - x;
    const h = Math.max(...contents.map(b => b.y+b.h)) + 12 - y;
    const box = {id:region.id,x,y,w,h};
    const hit = frames.find(f => !children.includes(f) && intersects(f,box));
    if (hit) {
      conflicts.push({id:region.id, name:region.name, reason:"与“"+hit.region.name+"”相交", with:hit.id});
      hidden.push(region.name);
      continue;
    }
    const tone = ["--accent","--ch1","--ch3","--ch4"][regions.indexOf(region)%4];
    frames.push({...box, region, tone});
  }
  return {frames:frames.reverse(), hidden, conflicts};
}
