import type { CircuitIR, NumExpr } from "../types";

const SI_PREFIXES: Array<{ exp: number; sym: string }> = [
  { exp: 9, sym: "G" },
  { exp: 6, sym: "M" },
  { exp: 3, sym: "k" },
  { exp: 0, sym: "" },
  { exp: -3, sym: "m" },
  { exp: -6, sym: "µ" },
  { exp: -9, sym: "n" },
  { exp: -12, sym: "p" },
  { exp: -15, sym: "f" },
];

export function formatSI(value: number | null | undefined, unit = "", digits = 3): string {
  if (value === null || value === undefined || !Number.isFinite(value)) return "—";
  if (value === 0) return unit ? `0 ${unit}` : "0";
  const abs = Math.abs(value);
  for (const p of SI_PREFIXES) {
    const scale = Math.pow(10, p.exp);
    if (abs >= scale * 0.999999 || p.exp === -15) {
      const scaled = value / scale;
      const num =
        Math.abs(scaled) >= 100
          ? scaled.toFixed(Math.max(0, digits - 2))
          : Math.abs(scaled) >= 10
            ? scaled.toFixed(Math.max(1, digits - 1))
            : scaled.toFixed(digits);
      const clean = num.replace(/\.0+$/, "").replace(/(\.\d*?[1-9])0+$/, "$1");
      return unit ? `${clean} ${p.sym}${unit}` : `${clean}${p.sym}`;
    }
  }
  return `${value.toExponential(2)} ${unit}`.trim();
}

export function formatFreq(hz: number | null | undefined): string {
  if (hz === null || hz === undefined || !Number.isFinite(hz)) return "—";
  return formatSI(hz, "Hz", 3);
}

export function formatTime(sec: number | null | undefined): string {
  if (sec === null || sec === undefined || !Number.isFinite(sec)) return "—";
  return formatSI(sec, "s", 3);
}

const SI_UNIT_RE = /^(Hz|hz|HZ|F|H|V|A|W|s|S|Ω|ohm|Ohm|OHM|ohms|Ohms|OHMS)?$/;

function siPrefixMultiplier(suf: string): number | null {
  if (!suf) return 1;
  if (/^meg/i.test(suf) && SI_UNIT_RE.test(suf.slice(3))) return 1e6;
  // Case-sensitive SI prefixes so M (mega) stays distinct from m (milli).
  // `f` is femto; a trailing `F` is the farad unit and is not stripped as femto.
  const prefixes: Array<[string, number]> = [
    ["G", 1e9],
    ["M", 1e6],
    ["k", 1e3],
    ["K", 1e3],
    ["m", 1e-3],
    ["u", 1e-6],
    ["U", 1e-6],
    ["µ", 1e-6],
    ["n", 1e-9],
    ["p", 1e-12],
    ["f", 1e-15],
  ];
  for (const [sym, mult] of prefixes) {
    if (suf.startsWith(sym) && SI_UNIT_RE.test(suf.slice(sym.length))) {
      return mult;
    }
  }
  // Bare `g` / `G` already handled; allow lowercase giga only as `g` + unit, not as a unit name.
  if (suf.startsWith("g") && SI_UNIT_RE.test(suf.slice(1))) return 1e9;
  if (SI_UNIT_RE.test(suf)) return 1;
  return null;
}

export function parseSIInput(raw: string): number | null {
  const s = raw.trim();
  if (!s) return null;
  const direct = Number(s);
  if (Number.isFinite(direct)) return direct;
  const m = s.match(/^([+-]?(?:\d+\.?\d*|\.\d+)(?:[eE][+-]?\d+)?)\s*([a-zA-ZµΩ]+)?$/);
  if (!m) return null;
  const base = Number(m[1]);
  if (!Number.isFinite(base)) return null;
  const mult = siPrefixMultiplier(m[2] ?? "");
  if (mult === null) return null;
  const value = base * mult;
  return Number.isFinite(value) ? value : null;
}

export function resolveNumExpr(
  expr: NumExpr | undefined,
  params: Record<string, number>,
  overrides: Record<string, number> = {}
): { value: number | null; paramName: string | null } {
  if (typeof expr === "number") return { value: expr, paramName: null };
  if (typeof expr === "string" && expr.startsWith("$")) {
    const name = expr.slice(1);
    const val = name in overrides ? overrides[name] : params[name];
    return { value: typeof val === "number" ? val : null, paramName: name };
  }
  return { value: null, paramName: null };
}

export function effectiveParams(
  circuit: CircuitIR | null,
  overrides: Record<string, number>
): Record<string, number> {
  if (!circuit) return {};
  return { ...(circuit.parameters ?? {}), ...overrides };
}

export function paramUnitHint(name: string): string {
  const n = name.toLowerCase();
  if (n.startsWith("v") || n.includes("volt")) return "V";
  if (n === "fsw" || n.startsWith("freq") || n.endsWith("hz")) return "Hz";
  if (n === "l" || n.startsWith("l_") || n.includes("esl")) return "H";
  if (n === "c" || n.startsWith("c_")) return "F";
  if (n.startsWith("r") && !n.includes("ref")) return "Ω";
  if (n.includes("esr") || n.includes("dcr")) return "Ω";
  if (n === "d" || n === "duty" || n === "dmin" || n === "dmax") return "";
  return "";
}

export function paramSliderBounds(name: string, baseValue: number): {
  min: number;
  max: number;
  step: number;
  isLog: boolean;
} {
  const n = name.toLowerCase();
  if (n === "d" || n === "duty" || n === "dmin" || n === "dmax") {
    return { min: 0.05, max: 0.92, step: 0.005, isLog: false };
  }
  if (baseValue <= 0) {
    return { min: baseValue - 10, max: baseValue + 10, step: 0.1, isLog: false };
  }
  if (
    n === "rload" ||
    n === "l" ||
    n === "c" ||
    n === "fsw" ||
    n === "ki" ||
    n === "kp" ||
    n.includes("esr") ||
    n.includes("esl") ||
    n.includes("dcr")
  ) {
    return {
      min: baseValue * 0.15,
      max: baseValue * 6.0,
      step: baseValue * 0.01,
      isLog: true,
    };
  }
  return {
    min: Math.max(1e-12, baseValue * 0.35),
    max: baseValue * 2.2,
    step: baseValue * 0.01,
    isLog: false,
  };
}
