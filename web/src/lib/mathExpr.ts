import { calculate } from "./wave";
export function extractProbeRefs(expr: string): string[] {
  const re = /\b([vis])\(([^()]+)\)/gi;
  const set = new Set<string>();
  let m: RegExpExecArray | null;
  while ((m = re.exec(expr)) !== null) {
    set.add(`${m[1].toLowerCase()}(${m[2].trim()})`);
  }
  return Array.from(set);
}

export function evalMathExpression(expr: string, series: Record<string, number[]>, t: number[]) {
  try {
    const selected = Object.fromEntries(extractProbeRefs(expr).map(name => [name, series[name]]));
    return calculate<{ values: number[]; error: null }>({ op: "math", expr, t, series: selected });
  } catch (e) {
    return { values: null, error: e instanceof Error ? e.message : String(e) };
  }
}

export function inferExprUnit(expr: string): string {
  const low = expr.toLowerCase();
  const fn = /^(ddt|d\/dt|deriv|idt|integral|integ)\((.*)\)$/.exec(low.trim());
  if (fn) {
    const unit = inferExprUnit(fn[2]);
    if (!unit) return "";
    if (fn[1].startsWith("d")) return unit + "/s";
    return unit === "W" ? "J" : unit === "A" ? "C" : unit + "·s";
  }
  if (low.includes("*") && low.includes("v(") && low.includes("i(")) return "W";
  if (low.includes("i(") && !low.includes("v(")) return "A";
  if (low.includes("v(") && !low.includes("i(")) return "V";
  return "";
}
