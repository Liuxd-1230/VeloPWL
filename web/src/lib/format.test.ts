import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { formatSI, parseSIInput } from "./format.ts";

function close(actual: number | null, expected: number, label: string) {
  assert.notEqual(actual, null, `${label} parsed as null`);
  const tol = Math.max(1e-18, Math.abs(expected) * 1e-12);
  assert.ok(
    Math.abs((actual as number) - expected) <= tol,
    `${label}: got ${actual}, expected ${expected}`
  );
}

describe("parseSIInput", () => {
  it("preserves mega vs milli and femto prefixes", () => {
    assert.equal(parseSIInput("1e308G"), null);
    close(parseSIInput("1M"), 1e6, "1M");
    close(parseSIInput("1MHz"), 1e6, "1MHz");
    close(parseSIInput("1 MHz"), 1e6, "1 MHz");
    close(parseSIInput("1m"), 1e-3, "1m");
    close(parseSIInput("1mHz"), 1e-3, "1mHz");
    close(parseSIInput("10fF"), 1e-14, "10fF");
    close(parseSIInput("10f"), 1e-14, "10f");
    close(parseSIInput("1fF"), 1e-15, "1fF");
    close(parseSIInput("1k"), 1e3, "1k");
    close(parseSIInput("1K"), 1e3, "1K");
    close(parseSIInput("1meg"), 1e6, "1meg");
    close(parseSIInput("2.2uF"), 2.2e-6, "2.2uF");
    close(parseSIInput("47µH"), 47e-6, "47µH");
  });

  it("round-trips formatSI output", () => {
    const samples: Array<[number, string]> = [
      [1e6, "Hz"],
      [1e-3, "Hz"],
      [1e-14, "F"],
      [1e-15, "F"],
      [2.2e-6, "F"],
      [47e-6, "H"],
      [1500, "Ω"],
      [1e9, "Hz"],
      [10, "F"],
    ];
    for (const [value, unit] of samples) {
      const formatted = formatSI(value, unit, 3);
      close(parseSIInput(formatted), value, `round-trip ${formatted}`);
      close(parseSIInput(formatSI(value, "", 3)), value, `bare ${value}`);
    }
  });

  it("still accepts plain numbers and scientific notation", () => {
    close(parseSIInput("12.5"), 12.5, "12.5");
    close(parseSIInput("1.5e+3"), 1500, "1.5e+3");
    close(parseSIInput("47e-6"), 47e-6, "47e-6");
  });
});
