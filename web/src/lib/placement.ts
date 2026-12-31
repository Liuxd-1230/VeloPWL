import type { CircuitIR } from "../types";
import {VERT_CENTER_X, HORIZ_W, buildCircuitGraph, elementBoundingBox, reflowCircuit, snapToGrid, type CircuitNodeData} from "./circuitLayout";
import {fitRegions} from "./regions";
import {lintCircuitSchematic} from "./schematicLint";
import type {RouteBox} from "./autoRouter";

export type PlacementCommand = {
  name:"find_placement"|"place_relative"|"optimize_layout";
  args:{id?:string; anchor?:string; direction?:"left"|"right"|"above"|"below";
    spacing?:"compact"|"normal"|"wide"; candidate?:number};
};
type Move = {id:string;x:number;y:number};
type Option = {moves:Move[]; cost:number; crossings:number; bends:number; wireLength:number};
type Result = {blocked:boolean; error?:string; candidates?:Option[]; moves?:Move[]; cost?:number};

function rendered(c:CircuitIR) {
  const graph = buildCircuitGraph(c,{},null,null,"select",new Set(),null,true,false,false,null);
  const boxes = new Map<string,RouteBox>();
  for (const n of graph.nodes) {
    if (n.type === "circuit") boxes.set(n.id,elementBoundingBox(n.id,n.position,n.data as CircuitNodeData));
    if (n.type === "subcircuit") boxes.set(n.id,{id:n.id,...n.position,w:160,h:80});
  }
  return {graph,boxes};
}

function separated(a:RouteBox,b:RouteBox) {
  return a.x+a.w+8 <= b.x || b.x+b.w+8 <= a.x || a.y+a.h+8 <= b.y || b.y+b.h+8 <= a.y;
}

function apply(c:CircuitIR,moves:Move[]) {
  const layout = {...c.layout};
  for (const {id,x,y} of moves) layout[id] = {...layout[id],x,y};
  return {...c,layout};
}

export function solvePlacement(c:CircuitIR, command:PlacementCommand):Result {
  const {name,args} = command;
  const fail = (error:string) => ({blocked:true,error});
  if (!args || typeof args !== "object" || Array.isArray(args)) return fail("布局参数无效");
  const optimize = name === "optimize_layout";
  const allowed = optimize ? [] : ["id","anchor","direction","spacing","candidate"];
  if (Object.keys(args).some(k => !allowed.includes(k))) return fail("请使用工具定义中的布局参数");
  const {boxes,graph} = rendered(c);
  const parts = new Set(c.elements.map(e => e.id));
  const movable = (id:string) => parts.has(id) && !c.layout?.[id]?.pinned;
  const score = (moves:Move[]):Option|null => {
    const next = apply(c,moves);
    const actual = rendered(next);
    let displacement = 0;
    for (const [id,b] of boxes) {
      const target = actual.boxes.get(id);
      if (!target) return null;
      const change = Math.abs(b.x-target.x)+Math.abs(b.y-target.y);
      if (change && (!movable(id) || !moves.some(m => m.id === id))) return null;
      displacement += change;
    }
    for (const move of moves) {
      const moved = actual.boxes.get(move.id);
      if (!moved || moved.x !== move.x || moved.y !== move.y) return null;
      for (const b of actual.boxes.values()) if (b.id !== move.id && !separated(moved,b)) return null;
    }
    if (fitRegions(c.regions ?? [],actual.graph.nodes).hidden.length) return null;
    const lint = lintCircuitSchematic(next,"layout");
    if (lint.issues.some(i => !["aspect","crossings"].includes(i.code))) return null;
    const {crossings,bends,wireLength} = lint;
    return {moves,crossings,bends,wireLength,
      cost:Math.round(240*crossings+40*bends+wireLength+0.2*displacement+8*moves.length)};
  };
  const options:Option[] = [];
  const visited = new Set<string>();
  const consider = (moves:Move[]) => {
    if (moves.some(m => !movable(m.id) || Math.abs(m.x)>1e6 || Math.abs(m.y)>1e6)) return;
    const key = JSON.stringify(moves);
    if (visited.has(key)) return;
    visited.add(key);
    const option = score(moves);
    if (option) options.push(option);
  };
  const place = (box:RouteBox,x:number,y:number) => {
    const candidate = {...box,x:snapToGrid(x),y:snapToGrid(y)};
    for (const b of boxes.values()) if (b.id !== box.id && !separated(candidate,b)) return;
    consider(candidate.x === box.x && candidate.y === box.y ? [] :
      [{id:box.id,x:candidate.x,y:candidate.y}]);
  };
  if (optimize) {
    consider([]);
    // Use topology positions as seeds only. Never reset orientations or hand-routed wires.
    const auto = rendered(reflowCircuit(c)).boxes;
    const all:Move[] = [];
    for (const [id,b] of boxes) {
      const pos = auto.get(id);
      if (movable(id) && pos && (pos.x !== b.x || pos.y !== b.y)) all.push({id,x:pos.x,y:pos.y});
    }
    consider(all);
    const lint = lintCircuitSchematic(c,"current");
    const affected = new Set(lint.issues.flatMap(i=>i.ids ?? []));
    for (const move of all.slice(0,8)) consider([move]);
    for (const id of [...affected].slice(0,4)) {
      const b = boxes.get(id);
      if (!b || !movable(id)) continue;
      for (const delta of [-96,96,-144,144]) {
        place(b,b.x+delta,b.y);
        place(b,b.x,b.y+delta);
      }
    }
  } else {
    const {id,anchor,direction,spacing="normal",candidate=1} = args;
    if (!id || !anchor || id===anchor || !parts.has(id) || !parts.has(anchor)) return fail("请选择两个不同的现有元件");
    if (!movable(id)) return fail(id+" 已固定");
    if (!direction || !["left","right","above","below"].includes(direction) ||
        !["compact","normal","wide"].includes(spacing) || !Number.isInteger(candidate) ||
        candidate < 1 || candidate > 3) return fail("方向、间距或候选序号无效");
    const box = boxes.get(id), ref = boxes.get(anchor);
    if (!box || !ref) return fail("请先展开包含目标元件的子电路");

    const gap = {compact:16,normal:48,wide:96}[spacing];
    const horizontal = direction==="left" || direction==="right";
    const currentGap = direction==="right" ? box.x-ref.x-ref.w :
      direction==="left" ? ref.x-box.x-box.w :
      direction==="above" ? ref.y-box.y-box.h : box.y-ref.y-ref.h;
    // The requested axis is a constraint, not a preference. The bounding
    // box includes labels, so align device centres, not the text extents.
    const node = (key:string) => graph.nodes.find(n => n.id === key)!.data as CircuitNodeData;
    const centre = (key:string) => node(key).isVerticalGnd ? VERT_CENTER_X : HORIZ_W/2;
    const xAligned = ref.x+centre(anchor)-centre(id);
    const aligned = horizontal ? box.y === ref.y : box.x === xAligned;
    if (currentGap >= gap && aligned) place(box,box.x,box.y);
    for (const extra of [0,24,48,80,112,144,192,240,288,384,480]) {
      const distance = gap+extra;
      const x = direction==="right" ? Math.ceil((ref.x+ref.w+distance)/8)*8 :
        direction==="left" ? Math.floor((ref.x-box.w-distance)/8)*8 : xAligned;
      const y = direction==="below" ? ref.y+ref.h+distance :
        direction==="above" ? ref.y-box.h-distance : ref.y;
      const count = options.length;
      place(box,x,y);
      if (options.length > count) options[count].cost += extra;
    }
    options.sort((a,b)=>a.cost-b.cost);
    if (!options.length) return fail("该方向没有通过检查的位置，请更换方向或先优化布局");
    if (name==="find_placement") return {blocked:false,candidates:options.slice(0,3).map(o =>
      ({...o,moves:o.moves.length ? o.moves : [{id,x:box.x,y:box.y}]}))};
    const choice = options[candidate-1];
    return choice ? {blocked:false,...choice} : fail("候选位置不存在，请重新查询");
  }
  options.sort((a,b)=>a.cost-b.cost);
  return options.length ? {blocked:false,...options[0]} : fail("没有通过检查的布局，原图已保留");
}

// Reflow can put an automatic part where the user pinned another one.
// Repair that target before committing, or preserve the whole original.
export function checkedReflow(c:CircuitIR):CircuitIR|null {
  const target = reflowCircuit(c);
  const result = solvePlacement(target,{name:"optimize_layout",args:{}});
  if (result.blocked || !result.moves) return null;
  return result.moves.length ? apply(target,result.moves) : target;
}
