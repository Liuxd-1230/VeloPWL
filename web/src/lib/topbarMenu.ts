export interface AnchorRect {
  top: number;
  bottom: number;
  left: number;
  right: number;
}

export function placeTopbarMenu(
  anchor: AnchorRect,
  viewport: { width: number; height: number },
  align: "left" | "right",
  menuWidth: number
): { top: number; left: number } {
  const top = Math.min(anchor.bottom + 6, Math.max(8, viewport.height - 48));
  const rawLeft = align === "right" ? anchor.right - menuWidth : anchor.left;
  const left = Math.max(8, Math.min(rawLeft, viewport.width - menuWidth - 8));
  return { top, left };
}
