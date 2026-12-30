import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { computeFftSpectrum } from "./fft.ts";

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
