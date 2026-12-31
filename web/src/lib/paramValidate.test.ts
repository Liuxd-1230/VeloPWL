import assert from "node:assert/strict";
import { describe, it } from "node:test";
import { validateParamValue } from "./paramValidate.ts";

describe("validateParamValue", () => {
  it("rejects non-numeric, zero, negative, and extreme inductance", () => {
    assert.ok(validateParamValue("L", null));
    assert.ok(validateParamValue("L", 0));
    assert.ok(validateParamValue("L", -1e-6));
    assert.ok(validateParamValue("C", 1e13));
    assert.equal(validateParamValue("L", 47e-6), null);
  });

  it("allows signed Vin", () => {
    assert.equal(validateParamValue("Vin", -12), null);
    assert.equal(validateParamValue("Vin", 12), null);
  });
});
