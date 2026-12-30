import { formatFreq } from "./format";

export function acPhaseHeaderSummary(
  mode: string | undefined,
  ac: { fcHz?: number | null; phaseMarginDeg?: number | null; dcGainDb?: number; maxMagDb?: number } | null | undefined
): string {
  if (!ac) return "";
  if (mode === "zout") {
    return `Zdc=${ac.dcGainDb?.toFixed(2) ?? "—"} dBΩ · Zmax=${ac.maxMagDb?.toFixed(2) ?? "—"} dBΩ`;
  }
  if (mode === "gvg") {
    return `Gvg DC=${ac.dcGainDb?.toFixed(2) ?? "—"} dB · peak=${ac.maxMagDb?.toFixed(2) ?? "—"} dB`;
  }
  const fc = ac.fcHz ? `fc=${formatFreq(ac.fcHz)}` : "";
  const pm =
    ac.phaseMarginDeg !== null && ac.phaseMarginDeg !== undefined ? ` · PM=${ac.phaseMarginDeg.toFixed(1)}°` : "";
  return `${fc}${pm}`;
}
