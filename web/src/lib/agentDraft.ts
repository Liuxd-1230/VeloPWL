import type { CircuitIR } from "../types";
import { buildCircuitGraph, elementBoundingBox, getElementPins, SCH_GRID, type CircuitNodeData } from "./circuitLayout";
import { fitRegions } from "./regions";
import { lintCircuitSchematic } from "./schematicLint";

export interface DraftProposal {
  new_document?:boolean;
  circuit: CircuitIR;
  changed: (keyof CircuitIR)[];
  valid: boolean;
  diagnostics: {message: string}[];
}

// Reference identity is the per-tab revision. Undoing to the same circuit
// still creates a new revision, so a late response cannot replace it.
export interface AgentBaseline {
  circuit: CircuitIR;
  overrides: Record<string, number>;
  generation: number;
}

export function snapshot(base: AgentBaseline): CircuitIR {
  return Object.keys(base.overrides).length
    ? {...base.circuit, parameters: {...base.circuit.parameters, ...base.overrides}}
    : base.circuit;
}

const titles: Record<keyof CircuitIR, string> = {
  schemaVersion:"格式版本", meta:"图纸信息", parameters:"参数", nodes:"节点", ground:"接地",
  signals:"信号", elements:"元件", analyses:"分析配置", layout:"位置与朝向", regions:"分区",
  wireOffsets:"走线", groups:"子电路",
};

export function reviewDraft(base: AgentBaseline, proposal: DraftProposal) {
  const before = snapshot(base);
  const next = {...before};
  const changes: string[] = [];
  for (const key of proposal.changed) {
    if (!Object.hasOwn(titles, key)) throw new Error("无法识别的原理图字段");
    const value = proposal.circuit[key];
    if (value === undefined) delete next[key];
    else Object.assign(next, {[key]:value});
    changes.push(titles[key]);
  }
  const oldIds = new Map(before.elements.map(e => [e.id,e]));
  const newIds = new Set(next.elements.map(e => e.id));
  const removed = [...oldIds.keys()].filter(id => !newIds.has(id));
  const added = next.elements.filter(e => !oldIds.has(e.id)).map(e => e.id);
  const paramChanges = Object.keys({...before.parameters,...next.parameters})
    .filter(k => before.parameters[k] !== next.parameters[k])
    .map(k => k + "  " + (before.parameters[k] ?? "—") + " → " + (next.parameters[k] ?? "—"));
  const graph = buildCircuitGraph(next, {}, null, null, "select", new Set(), null, true, false, false, null);
  const {hidden,frames,conflicts} = fitRegions(next.regions ?? [], graph.nodes);
  const lint = lintCircuitSchematic(next, "草稿");
  const hard = new Set(["overlap","wire-through-body","missing-endpoint","handle-type","non-ortho"]);
  const existing = new Set(lintCircuitSchematic(before, "草稿").issues.map(i => i.message));
  const introduced = lint.issues.filter(i => hard.has(i.code) && !existing.has(i.message));
  const problemIds = new Set(introduced.flatMap(i => i.ids ?? []));
  const newIssues = [...new Set(introduced
    .map(i => i.message.replace(/^草稿: /, "").replace(/^.+ \(([^()]+)\) penetrates (.+)$/, "$1 导线穿过 $2")
      .replace(" overlaps ", " 与 ")
      .replace(" penetrates ", " 穿过 ").replace(/^(.*) 与 (.*)$/, "$1 与 $2 重叠")))];
  const previousHidden = before.regions?.length
    ? fitRegions(before.regions, buildCircuitGraph(before, {}, null, null, "select", new Set(), null, true, false, false, null).nodes).conflicts.map(c => c.id)
    : [];
  const newDocument=proposal.new_document===true;
  const layoutOnly = !newDocument && proposal.changed.every(k => ["layout","regions","wireOffsets"].includes(k));
  const movedPin = Object.entries(before.layout ?? {}).find(([id,l]) => l.pinned &&
    (!newIds.has(id) || !next.layout?.[id]?.pinned || next.layout[id].x !== l.x || next.layout[id].y !== l.y));
  if (!newDocument && movedPin) newIssues.unshift(movedPin[0]+" 已固定");
  const blocked = !proposal.valid || newIssues.length > 0 ||
    conflicts.some(c => proposal.changed.includes("regions") || !previousHidden.includes(c.id));
  const diagnostics = proposal.diagnostics.map(d => d.message
    .replace(/^orphan node: (.+)$/, "未连接节点 $1")
    .replace(/^floating node component \(no DC path to ground\): (.+)$/, "缺少直流接地路径 · $1"));
  const reason = diagnostics[0] ?? newIssues[0] ?? (conflicts[0] && conflicts[0].name + " · " + conflicts[0].reason);
  return {newDocument,before,next,changes,added,removed,paramChanges,frames,hidden,conflicts,problemIds,graph,lint,newIssues,layoutOnly,blocked,diagnostics,reason};
}

// Both browser review and model feedback use the same graph and acceptance rules.
export function inspectDraft(base: AgentBaseline, proposal: DraftProposal | null, detailed: boolean) {
  const r = reviewDraft(base, proposal ?? {changed:[], valid:true, circuit:base.circuit, diagnostics:[]});
  const components = r.graph.nodes.filter(n => n.type === "circuit");
  const relevant = new Set([...r.problemIds, ...r.conflicts.flatMap(c =>
    r.next.regions?.find(region => region.id === c.id)?.members ?? [])]);
  const selected = [...components].sort((a,b) => Number(relevant.has(b.id))-Number(relevant.has(a.id)))
    .filter(n => detailed || relevant.has(n.id)).slice(0,detailed ? 44 : 12);
  const parts = selected.map(n => {
    const data = n.data as CircuitNodeData;
    const b = elementBoundingBox(n.id, n.position, data);
    const pins = getElementPins(data.element, r.next.ground || "gnd");
    return {id:n.id,kind:data.element.kind,pinned:r.next.layout?.[n.id]?.pinned,...n.position,bounds:[b.x,b.y,b.w,b.h],
      nets:pins.elecNodes,inputs:pins.signalInputs,outputs:pins.signalOutputs};
  });
  return {blocked:r.blocked, grid:SCH_GRID, issues:r.newIssues.slice(0,10),
    existing:detailed ? r.lint.issues.filter(i => i.code === "overlap" || i.code === "wire-through-body")
      .slice(0,8).map(i => i.message) : undefined,
    conflicts:r.conflicts.slice(0,8), parts, count:components.length,
    regions:r.frames.slice(0,24).map(f => ({id:f.id,name:f.region.name,bounds:[f.x,f.y,f.w,f.h],
      members:detailed ? f.region.members : undefined})),
    bends:r.lint.bends, crossings:r.lint.crossings};
}
