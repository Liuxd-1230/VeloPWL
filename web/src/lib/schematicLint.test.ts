import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { insertLoopBodeKit } from "./circuitEdit.ts";
import { buildCircuitGraph } from "./circuitLayout.ts";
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

  it("loads all 9 built-in examples", () => {
    assert.equal(examples.length, 9);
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

  it("example display names drop milestone prefixes", () => {
    for (const ex of examples) {
      const name = String(ex.circuit.meta?.name ?? "");
      assert.equal(/^m\d/i.test(name), false, `${ex.id} still exposes milestone name ${name}`);
    }
  });
});
