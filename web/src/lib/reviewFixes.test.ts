import assert from "node:assert/strict";
import { readdirSync, readFileSync } from "node:fs";
import { dirname, join } from "node:path";
import { describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { insertLoopBodeKit } from "./circuitEdit.ts";
import { buildCircuitGraph, RAIL_Y } from "./circuitLayout.ts";
import { acPhaseHeaderSummary } from "./acPhaseSummary.ts";
import { nextDirtyFlag } from "./dirtyState.ts";
import { handleExists, listNodeHandles } from "./schematicHandles.ts";
import { lintCircuitSchematic } from "./schematicLint.ts";
import { placeTopbarMenu } from "./topbarMenu.ts";
import type { CircuitIR } from "../types.ts";

const root = join(dirname(fileURLToPath(import.meta.url)), "../..");
const examplesDir = join(root, "../examples");

function loadClosedLoop(): CircuitIR {
  return JSON.parse(readFileSync(join(examplesDir, "m3b_buck_closed_loop.circuit.json"), "utf8")) as CircuitIR;
}

describe("review regression gates", () => {
  it("places topbar menus inside the viewport at desktop, 768, and 375 widths", () => {
    for (const width of [1280, 768, 375]) {
      const pos = placeTopbarMenu(
        { top: 8, bottom: 38, left: width - 40, right: width - 8 },
        { width, height: 800 },
        "right",
        184
      );
      assert.ok(pos.left >= 8, `menu left ${pos.left} at ${width}`);
      assert.ok(pos.left + 184 <= width - 8, `menu right overflow at ${width}`);
      assert.ok(pos.top >= 38);
    }
    const css = readFileSync(join(root, "src/styles.css"), "utf8");
    assert.match(css, /\.doc-popover\.is-portal/);
    assert.match(css, /\.more-menu\.is-portal/);
  });

  it("does not mark the initial hydrated circuit dirty", () => {
    const first = nextDirtyFlag(false, true);
    assert.equal(first.dirty, false);
    assert.equal(first.hydrated, true);
    assert.equal(nextDirtyFlag(true, true).dirty, true);
  });

  it("omits loop-gain fc/PM from Zout and Gvg phase headers", () => {
    const ac = { fcHz: 2205, phaseMarginDeg: 104.2, dcGainDb: 12.5, maxMagDb: 18.1 };
    assert.equal(acPhaseHeaderSummary("zout", ac).includes("fc="), false);
    assert.equal(acPhaseHeaderSummary("zout", ac).includes("PM="), false);
    assert.equal(acPhaseHeaderSummary("gvg", ac).includes("fc="), false);
    assert.match(acPhaseHeaderSummary("loop_gain", ac), /fc=/);
  });

  it("initial examples load effect does not depend on acOpts", () => {
    const src = readFileSync(join(root, "src/App.tsx"), "utf8");
    assert.equal(src.includes("[runFullRest, isPopoutScope, applyScopeSnapshot, acOpts]"), false);
    assert.match(src, /\[runFullRest, isPopoutScope, applyScopeSnapshot\]/);
  });

  it("junction and bode_probe expose matching source/target handles", () => {
    const kit = insertLoopBodeKit(loadClosedLoop()).circuit;
    const graph = buildCircuitGraph(kit, {}, null, null, "select", new Set(), null, true, false, false, null);
    const bp = graph.nodes.find((n) => n.id.startsWith("BP"));
    assert.ok(bp);
    assert.equal(handleExists(bp!, "pin:den-tgt", "target"), true);
    assert.equal(handleExists(bp!, "pin:num-tgt", "target"), true);
    const junc = graph.nodes.find((n) => n.type === "junction");
    assert.ok(junc);
    assert.equal(handleExists(junc!, "top", "source"), true);
    assert.equal(handleExists(junc!, "top-tgt", "target"), true);
    for (const edge of graph.edges) {
      const src = graph.nodes.find((n) => n.id === edge.source)!;
      const dst = graph.nodes.find((n) => n.id === edge.target)!;
      assert.equal(handleExists(src, edge.sourceHandle, "source"), true, `${edge.id} source ${edge.sourceHandle}`);
      assert.equal(handleExists(dst, edge.targetHandle, "target"), true, `${edge.id} target ${edge.targetHandle}`);
    }
    const inj = graph.edges.filter((e) => e.target === bp!.id && e.targetHandle === "pin:den-tgt");
    assert.ok(inj.length >= 1, "vfb_inj -> BP.den edge is emitted");
  });

  it("committing L1 drag down keeps the vout rail and tap off R1", () => {
    const base = loadClosedLoop();
    const graph0 = buildCircuitGraph(base, {}, null, null, "select", new Set(), null, true, false, false, null);
    const l1 = graph0.nodes.find((n) => n.id === "L1")!;
    const r1 = graph0.nodes.find((n) => n.id === "R1")!;
    const tap0 = graph0.nodes.find((n) => n.id === "__junc_vout_tap")!;
    const committed: CircuitIR = {
      ...base,
      layout: {
        ...(base.layout ?? {}),
        L1: { x: l1.position.x, y: l1.position.y + 160 },
      },
    };
    const graph1 = buildCircuitGraph(committed, {}, null, null, "select", new Set(), null, true, false, false, null);
    const tap1 = graph1.nodes.find((n) => n.id === "__junc_vout_tap")!;
    assert.equal(tap1.position.y, tap0.position.y);
    assert.ok(Math.abs(tap1.position.y + 8 - RAIL_Y) < 1);
    const report = lintCircuitSchematic(committed, "l1-commit");
    const throughR1 = report.issues.filter((i) => i.code === "wire-through-body" && i.message.includes("R1"));
    assert.equal(throughR1.length, 0, throughR1.map((i) => i.message).join("\n"));
    assert.ok(r1);
  });

  it("dragging C1 above the rail keeps a source top handle and does not drop the wire", () => {
    const base = loadClosedLoop();
    const graph0 = buildCircuitGraph(base, {}, null, null, "select", new Set(), null, true, false, false, null);
    const c1 = graph0.nodes.find((n) => n.id === "C1")!;
    const graph1 = buildCircuitGraph(
      base,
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
      { C1: { x: c1.position.x, y: c1.position.y - 130 } }
    );
    const drop = graph1.edges.find((e) => e.target === "C1" && String(e.source).startsWith("__junc_vout"));
    assert.ok(drop, "C1 drop wire still emitted");
    const junc = graph1.nodes.find((n) => n.id === drop!.source)!;
    assert.equal(handleExists(junc, drop!.sourceHandle, "source"), true);
    assert.equal(drop!.sourceHandle, "top");
    const report = lintCircuitSchematic(
      { ...base, layout: { ...(base.layout ?? {}), C1: { x: c1.position.x + 210, y: c1.position.y - 130 } } },
      "c1-above-rail"
    );
    assert.equal(report.issues.filter((i) => i.code === "handle-type").length, 0);
  });

  it("fresh auto-layout lint includes handle-type checks for wizard and bode kit", () => {
    const files = readdirSync(examplesDir).filter((f) => f.endsWith(".circuit.json"));
    assert.equal(files.length, 9);
    const closed = loadClosedLoop();
    const kit = insertLoopBodeKit({ ...closed, layout: undefined }).circuit;
    const report = lintCircuitSchematic(kit, "kit-auto");
    assert.equal(report.issues.filter((i) => i.code === "handle-type").length, 0);
    assert.ok(listNodeHandles(buildCircuitGraph(kit, {}, null, null, "select", new Set(), null, true, false, false, null).nodes.find((n) => n.id.startsWith("BP"))!).length >= 2);
  });
});
