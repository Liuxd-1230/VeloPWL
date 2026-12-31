import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { duplicateElementsInCircuit, outputDiagnostics, connectElementPins, disconnectEdgeInCircuit, insertLoopBodeKit, renameElementId, renameNetLabel } from "./circuitEdit.ts";
import { buildCircuitGraph, reflowCircuit, pinWorldPos } from "./circuitLayout.ts";
import { collectGraphWireYs, lintCircuitSchematic } from "./schematicLint.ts";
import { WIZARD_BOOST, WIZARD_BUCK, WIZARD_FLYBACK } from "./wizardFixtures.ts";
import type { CircuitIR } from "../types.ts";

const examplesDir = join(dirname(fileURLToPath(import.meta.url)), "../../../examples");

function loadExamples(): Array<{ id: string; circuit: CircuitIR }> {
  return readdirSync(examplesDir)
    .filter((f) => f.endsWith(".circuit.json"))
    .sort()
    .map((f) => ({
      id: f.replace(/\.circuit\.json$/, ""),
      circuit: JSON.parse(readFileSync(join(examplesDir, f), "utf8")) as CircuitIR,
    }));
}

function assertClean(label: string, circuit: CircuitIR) {
  const report = lintCircuitSchematic(circuit, label);
  // Prevent routing regressions even when all pin and obstacle checks pass.
  const [crossings, bends] = label.includes("pcmc") ? [9, 31] :
    label.includes("loop-bode") ? [9, 26] :
    label.includes("closed_loop") || label.includes("load_step") ? [4, 20] :
    label.includes("cot_buck") ? [3, 19] : [2, 15];
  assert.ok(report.crossings <= crossings, label + " excess crossings: " + report.crossings);
  assert.ok(report.bends <= bends, label + " excess bends: " + report.bends);
  assert.ok(report.pass, label + JSON.stringify(report.issues));
  const hard = report.issues.filter((i) =>
    ["overlap", "wire-through-body", "off-grid-node", "off-grid-pin", "off-grid-wire", "non-ortho", "missing-endpoint", "handle-type"].includes(
      i.code
    )
  );
  assert.equal(
    hard.length,
    0,
    `${label} lint failed:\n${hard.map((i) => i.message).join("\n")}\noverlaps=${report.overlaps} penetrations=${report.penetrations} offGrid=${report.offGrid}`
  );
}

describe("schematic lint gate", () => {
  const examples = loadExamples();

  for (const reversed of [false, true]) {
    it(`keeps a parallel resistor off the main rail (reversed=${reversed})`, () => {
      const base = examples.find(e => e.id.includes("m1_buck_12v5v_ccm"))!.circuit;
      const r = { id: "R2", kind: "resistor", r: 10, p: reversed ? "vout" : "sw", n: reversed ? "sw" : "vout" };
      const input = { ...base, elements: [r, ...base.elements] };
      const c = reflowCircuit(input);
      assert.deepEqual(c.elements, input.elements);
      assert.deepEqual(reflowCircuit(c), c);
      const graph = buildCircuitGraph(c, {}, null, null, "select", new Set(), null, true, false, false, null);
      const drops = graph.edges.filter(e => e.target === "R2" || e.source === "R2");
      assert.equal(drops.length, 2);
      for (const edge of drops) {
        const tee = graph.nodes.find(n => n.id === edge.source)!;
        const resistor = graph.nodes.find(n => n.id === "R2")!;
        assert.equal(tee.type, "junction");
        const start = pinWorldPos(tee, edge.sourceHandle);
        const end = pinWorldPos(resistor, edge.targetHandle);
        assert.equal(end.x - start.x, edge.data?.netName === "sw" ? 32 : -32);
        assert.equal(end.y - start.y, 112);
      }
      assertClean("parallel", c);
    });
  }

  it("keeps a raised inductor and differential feedback on separate nets through reflow", () => {
    const base = examples.find(e => e.id.includes("m1_buck_12v5v_ccm"))!.circuit;
    const original: CircuitIR = {
      ...base, layout: { L1: {x:512,y:-80}, R2: {flipX:true}, SUM1: {x:480,y:352} },
      elements: [...base.elements,
        {id:"R2",kind:"resistor",p:"vout",n:"sw",r:10},
        {id:"SUM1",kind:"summer",ins:["vout","sw"],weights:[1,-1],out:"vin"},
        {id:"GAIN1",kind:"gain",in:"gain1_in",out:"gain1_out",k:1}],
    };
    assert.match(outputDiagnostics(original)[0].message, /SUM1.*vin/);
    assert.equal(connectElementPins(original,"SUM1","pin:out","V1","pin:p"), null);
    assert.equal(connectElementPins(original,"__junc_vin_0","left","SUM1","pin:out-tgt"), null);
    const wired = connectElementPins(original,"SUM1","pin:out-tgt","GAIN1","pin:in")!;
    assert.deepEqual(wired,connectElementPins(original,"GAIN1","pin:in-tgt","SUM1","pin:out"));
    assert.deepEqual(outputDiagnostics(wired),[]);
    assert.equal(wired.elements.find(e=>e.id==="V1")!.p,"vin");
    assert.equal(wired.elements.find(e=>e.id==="GAIN1")!.in,"sum1_out");
    for (const c of [wired, reflowCircuit(wired)]) {
      const graph = buildCircuitGraph(c, {}, null, null, "select", new Set(), null, true, false, false, null);
      const x = (id:string) => graph.nodes.find(n=>n.id===id)!.position.x;
      assert.ok(x("__junc_sw_tap") < x("SUM1") && x("SUM1") < x("__junc_vout_tap"));
      assert.ok(x("GAIN1") > x("SUM1")+96);
      assert.equal(graph.edges.find(e=>e.source==="__junc_sw_tap" && e.target==="SUM1")?.targetHandle,"pin:ins:1-tgt");
      assert.equal(graph.edges.find(e=>e.source==="__junc_vout_tap" && e.target==="SUM1")?.targetHandle,"pin:ins:0-tgt");
      assert.equal(lintCircuitSchematic(c).crossings,0);
      assertClean("differential",c);
    }
  });

  it("keeps a signal driver and its existing loads when wiring backwards", () => {
    const base = examples.find(e => e.id.includes("m1_buck_12v5v_ccm"))!.circuit;
    const c = {...base,elements:[...base.elements,
      {id:"A",kind:"gain",in:"sw",out:"a_out",k:1},
      {id:"B",kind:"gain",in:"a_out",out:"b_out",k:1},
      {id:"C",kind:"gain",in:"vout",out:"c_out",k:1}]};
    const wired = connectElementPins(c,"C","pin:in","A","pin:out-tgt")!;
    assert.equal(wired.elements.find(e=>e.id==="A")!.out,"a_out");
    assert.equal(wired.elements.find(e=>e.id==="B")!.in,"a_out");
    assert.equal(wired.elements.find(e=>e.id==="C")!.in,"a_out");
    const sensed=connectElementPins(wired,"C","pin:in","L1","pin:p")!;
    assert.equal(sensed.elements.find(e=>e.id==="L1")!.p,"sw");
    assert.equal(sensed.elements.find(e=>e.id==="C")!.in,"sw");
  });

  it("duplicates a driver without stealing existing loads or introducing a second driver", () => {
    const base = examples.find(e => e.id.includes("m1_buck_12v5v_ccm"))!.circuit;
    const source = {id:"A1",kind:"gain",in:"sw",out:"sense",k:1};
    const load = {id:"B1",kind:"gain",in:"sense",out:"error",k:1};
    const other = {id:"C1a",kind:"gain",in:"sense",out:"another",k:1};
    const before = {...base, signals:["sense","error","another"], elements:[...base.elements,source,load,other]};
    const {circuit:after} = duplicateElementsInCircuit(before, [source,load], {});
    assert.deepEqual(outputDiagnostics(after), []);
    assert.equal(after.elements.find(e=>e.id==="C1a")!.in,"sense");
    const copy = after.elements.find(e=>e.id==="A2")!;
    assert.notEqual(copy.out,"sense");
    assert.equal(after.elements.find(e=>e.id==="B2")!.in, copy.out);
    assert.equal(connectElementPins(before,"A1","pin:in","B1","pin:in"),null);
  });

  it("connects real pin fields in either direction, including rail taps", () => {
    const c = examples.find(e => e.id.includes("closed_loop"))!.circuit;
    const next = connectElementPins(c, "__junc_vout_tap", "right", "L1", "pin:p-tgt")!;
    const l = next.elements.find(e => e.id === "L1")!;
    assert.equal(l.p, "vout");
    assert.ok(!("p-tgt" in l));
    const back = connectElementPins(c, "L1", "pin:p-tgt", "__junc_vout_tap", "left")!;
    assert.deepEqual(back, next);
  });

  it("disconnects the actual branch without introducing a clock", () => {
    const c = examples.find(e => e.id.includes("closed_loop"))!.circuit;
    const sw = disconnectEdgeInCircuit(c, "S1", "gate", "control.signal").elements.find(e => e.id === "S1")!;
    assert.equal(sw.control.type, "signal");
    assert.notEqual(sw.control.signal, "gate");
    const same = { ...c, elements: c.elements.map(e => e.id === "R1" ? { ...e, n: e.p } : e) };
    const r = disconnectEdgeInCircuit(same, "R1", "vout", "n").elements.find(e => e.id === "R1")!;
    assert.equal(r.p, "vout");
    assert.notEqual(r.n, r.p);
    assert.equal(renameNetLabel(c, "vout", "vin"), null);
    assert.equal(renameNetLabel(c, "vout", c.ground), null);
  });

  it("keeps current sensing, group membership and placement when renaming L1", () => {
    const c = examples.find(e => e.id.includes("pcmc"))!.circuit;
    const renamed = renameElementId({ ...c, layout: { L1: { x: 16, y: 32 } },
      groups: [{ id: "G1", name: "LC", members: ["L1", "C1"], collapsed: false }] }, "L1", "L7")!;
    assert.deepEqual(renamed.layout?.L7, { x: 16, y: 32 });
    assert.equal(renamed.layout?.L1, undefined);
    assert.ok(renamed.groups![0].members.includes("L7"));
    assert.ok(renamed.elements.some(e => e.ins?.includes("i(L7)")));
  });

  it("loads all built-in examples", () => {
    assert.ok(examples.length >= 10);
  });

  for (const ex of examples) {
    it(`clean saved layout: ${ex.id}`, () => {
      assertClean(ex.id, ex.circuit);
    });
    it(`clean auto layout: ${ex.id}`, () => {
      assertClean(`${ex.id}-auto`, { ...ex.circuit, layout: undefined });
    });
  }

  it("clean layout: wizard buck", () => assertClean("wizard-buck", WIZARD_BUCK));
  it("clean layout: wizard boost", () => assertClean("wizard-boost", WIZARD_BOOST));
  it("clean layout: wizard flyback", () => assertClean("wizard-flyback", WIZARD_FLYBACK));

  it("clean layout: loop bode kit on closed-loop buck", () => {
    const base = examples.find((e) => e.id.includes("closed_loop"))?.circuit ?? examples[0].circuit;
    const kit = insertLoopBodeKit(base).circuit;
    assertClean("loop-bode-kit", kit);
    const graph = buildCircuitGraph(kit, {}, null, null, "select", new Set(), null, true, false, false, null);
    const bp = kit.elements.find((e) => e.kind === "bode_probe");
    const vac = kit.elements.find((e) => e.kind === "ac_source");
    assert.ok(bp && vac, "kit inserts VAC and BP");
    const bpEdges = graph.edges.filter((e) => e.source === bp!.id || e.target === bp!.id);
    assert.ok(bpEdges.length >= 2, "bode_probe num/den wires are present");
    assert.ok(
      bpEdges.every((e) => String(e.targetHandle ?? "").startsWith("pin:num") || String(e.targetHandle ?? "").startsWith("pin:den") || e.source.startsWith("__junc_") || e.target.startsWith("__junc_")),
      "bode_probe uses mapped num/den handles"
    );
    const inj = graph.edges.filter((e) => e.data?.netName === "vfb_inj" || String(e.id).includes("vfb_inj"));
    assert.ok(inj.length >= 1, "vfb_inj feedback injection is drawn");
  });

  it("dragging R1 or L1 does not move unrelated gate / vref wires", () => {
    const closed = examples.find((e) => e.id.includes("closed_loop"));
    assert.ok(closed);
    const graph0 = buildCircuitGraph(closed!.circuit, {}, null, null, "select", new Set(), null, true, false, false, null);
    const before = collectGraphWireYs(closed!.circuit);
    for (const dragId of ["R1", "L1"] as const) {
      const node = graph0.nodes.find((n) => n.id === dragId);
      assert.ok(node, `${dragId} present`);
      const after = collectGraphWireYs(closed!.circuit, {
        [dragId]: { x: node!.position.x, y: node!.position.y + 160 },
      });
      for (const [eid, ys] of before) {
        if (!eid.includes("gate") && !eid.includes("vref")) continue;
        if (eid.includes(dragId)) continue;
        const next = after.get(eid);
        assert.ok(next, `edge ${eid} still present after dragging ${dragId}`);
        assert.deepEqual(next, ys, `unrelated edge ${eid} moved when ${dragId} was dragged`);
      }
      const tapBefore = graph0.nodes.find((n) => n.id === "__junc_vout_tap");
      const graphAfter = buildCircuitGraph(
        closed!.circuit,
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
        { [dragId]: { x: node!.position.x, y: node!.position.y + 160 } }
      );
      const tapAfter = graphAfter.nodes.find((n) => n.id === "__junc_vout_tap");
      assert.ok(tapBefore && tapAfter, "vout feedback tap exists");
      assert.equal(tapAfter!.position.y, tapBefore!.position.y, `vout tap Y jumped when ${dragId} was dragged`);
    }
  });

  it("keeps the feedback tap and routing stable when C1 moves above the rail past R1", () => {
    const base = examples.find(e => e.id.includes("closed_loop"))!.circuit;
    const move = { C1: { x: 864, y: -32 } };
    const committed = { ...base, layout: { ...base.layout, ...move } };
    const graph = (c: CircuitIR, live?: typeof move) =>
      buildCircuitGraph(c, {}, null, null, "select", new Set(), null, true, false, false, null, live);
    const tap = (c: CircuitIR, live?: typeof move) =>
      graph(c, live).nodes.find(n => n.id === "__junc_vout_tap")!.position;
    for (const phase of ["preview", "commit"]) {
      const c = phase === "preview" ? base : committed;
      const live = phase === "preview" ? move : undefined;
      const report = lintCircuitSchematic(c, phase, live);
      assert.equal(report.penetrations, 0, JSON.stringify(report.issues));
      assert.deepEqual(tap(c, live), tap(base));
      const { nodes, edges } = graph(c, live);
      const drop = edges.find(e => e.target === "C1" && e.data?.netName === "vout")!;
      assert.equal(drop.source, "__junc_vout_0");
      const track = nodes.find(n => n.id === drop.source)!.position.x + 8;
      assert.ok(track < move.C1.x || track > move.C1.x + 48);
    }
  });

  it("example display names drop milestone prefixes", () => {
    for (const ex of examples) {
      const name = String(ex.circuit.meta?.name ?? "");
      assert.equal(/^m\d/i.test(name), false, `${ex.id} still exposes milestone name ${name}`);
    }
  });
});
