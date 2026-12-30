export function validateParamValue(name: string, value: number | null): string | null {
  if (value === null || !Number.isFinite(value)) {
    return `参数 ${name} 不是有效数值`;
  }
  if (Math.abs(value) > 1e12) {
    return `参数 ${name} 超出允许范围`;
  }
  const n = name.toLowerCase();
  const mustBePositive =
    n === "l" ||
    n === "c" ||
    n === "fsw" ||
    n === "rload" ||
    n.startsWith("r") ||
    n.includes("esr") ||
    n.includes("esl") ||
    n.includes("dcr") ||
    n === "tsw";
  if (mustBePositive && value <= 0) {
    return `参数 ${name} 必须为正数`;
  }
  if ((n === "d" || n === "duty" || n === "dmin" || n === "dmax") && (value <= 0 || value >= 1)) {
    return `参数 ${name} 必须在 (0, 1) 内`;
  }
  return null;
}
