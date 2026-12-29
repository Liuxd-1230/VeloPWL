export type ThemeMode = "system" | "light" | "dark";
export const THEME_KEY = "velopwl-theme";
export function readTheme(): ThemeMode {
  try { const v = localStorage.getItem(THEME_KEY); return v === "light" || v === "dark" ? v : "system"; } catch { return "system"; }
}
export function effectiveTheme(mode: ThemeMode): "light" | "dark" {
  if (mode === "light") return "light";
  if (mode === "dark") return "dark";
  return window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
}
export function applyTheme(mode: ThemeMode) {
  const e = effectiveTheme(mode);
  document.documentElement.dataset.theme = e;   // data-theme="light|dark"
  try { localStorage.setItem(THEME_KEY, mode); } catch {}
}
export function watchSystemTheme(mode: ThemeMode, cb: () => void): () => void {
  const mq = window.matchMedia("(prefers-color-scheme: dark)");
  const h = () => { if (mode === "system") cb(); };
  mq.addEventListener?.("change", h);
  return () => mq.removeEventListener?.("change", h);
}
