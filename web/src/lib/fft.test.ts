import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { computeFftSpectrum } from "./fft.ts";
import { readFileSync } from "node:fs";
import { loadWave } from "./wave.ts";
await loadWave(readFileSync(new URL("../../public/wave.wasm", import.meta.url)));

function sineWave(cycles: number, samples = 2048, freqHz = 1000, harmonic2 = 0) {
  const duration = cycles / freqHz;
  const t: number[] = [];
  const y: number[] = [];
  for (let i = 0; i < samples; i++) {
    const ti = (i / (samples - 1)) * duration;
    t.push(ti);
    y.push(Math.sin(2 * Math.PI * freqHz * ti) + harmonic2 * Math.sin(4 * Math.PI * freqHz * ti));
  }
  return { t, y };
}

describe("computeFftSpectrum THD", () => {
  it("does not inflate THD of a pure sine when the fundamental is in bin 1 or 2", () => {
    for (const cycles of [1, 2, 4, 8]) {
      const { t, y } = sineWave(cycles);
      const result = computeFftSpectrum(t, y, 2048);
      assert.ok(result, `FFT failed for ${cycles} cycle(s)`);
      assert.ok(result!.thdPct !== null, `THD missing for ${cycles} cycle(s)`);
      assert.ok(
        result!.thdPct! < 5,
        `pure sine THD for ${cycles} cycle(s) was ${result!.thdPct}% (fundamental window leak)`
      );
    }
  });

  it("still reports elevated THD when a real second harmonic is present", () => {
    const { t, y } = sineWave(8, 2048, 1000, 0.2);
    const result = computeFftSpectrum(t, y, 2048);
    assert.ok(result?.thdPct !== null);
    assert.ok(
      result!.thdPct! > 10,
      `expected measurable THD from 20% 2nd harmonic, got ${result!.thdPct}%`
    );
  });
});

import { designKFactorClient, predictLoopClient, recoverPlantPoints, synthesizeRcBom } from "./compensator.ts";

it("shares native K-factor, network and margin calculations through WASM", () => {
  const plant = [100, 1000, 10000].map(freqHz => ({
    freqHz, magDb: -20 * Math.log10(freqHz / 1000), phaseDeg: -140, re: 0, im: 0,
  }));
  const spec = designKFactorClient("type3", plant, 1000, 55, 10000);
  const preview = predictLoopClient(spec, plant);
  assert.ok(Math.abs(preview.fcHz! - 1000) < 1e-6);
  assert.ok(Math.abs(preview.phaseMarginDeg! - 55) < 1e-6);
  assert.ok(synthesizeRcBom(spec).c3F! > 0);
  const loop = plant.map((p,i) => ({...p, magDb:preview.loopMagDb[i], phaseDeg:preview.loopPhaseDeg[i]}));
  const recovered = recoverPlantPoints(loop, "loop_gain", spec);
  assert.ok(Math.abs(recovered[0].phaseDeg + 140) < 1e-8);
  assert.ok(Math.abs(recovered[1].magDb) < 1e-8);
});
