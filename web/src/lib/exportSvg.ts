//! Export the live ReactFlow schematic viewport as a standalone vector .svg file.

function resolveCssVars(str: string, cs: CSSStyleDeclaration): string {
  return str.replace(/var\((--[a-zA-Z0-9_-]+)\)/g, (_m, name) => {
    const val = cs.getPropertyValue(name).trim();
    return val || "#94a3b8";
  });
}

function escapeXml(s: string): string {
  return s
    .replace(/&/g, "&amp;")
    .replace(/</g, "&lt;")
    .replace(/>/g, "&gt;")
    .replace(/"/g, "&quot;");
}

export function captureSchematicSvgString(): string | null {
  const viewport = document.querySelector(".react-flow__viewport") as HTMLElement | null;
  if (!viewport) return null;

  const cs = getComputedStyle(document.documentElement);
  const bg = cs.getPropertyValue("--bg").trim() || "#0b0d10";
  const ink = cs.getPropertyValue("--ink").trim() || "#e2e8f0";
  const muted = cs.getPropertyValue("--muted").trim() || "#8b98a9";
  const wire = cs.getPropertyValue("--wire").trim() || "#94a3b8";

  const nodes = Array.from(viewport.querySelectorAll(".react-flow__node")) as HTMLElement[];
  if (nodes.length === 0) return null;

  let minX = Infinity;
  let minY = Infinity;
  let maxX = -Infinity;
  let maxY = -Infinity;

  const parsedNodes = nodes.map((el) => {
    const tf = el.style.transform || "";
    const m = tf.match(/translate\(([-\d.]+)px,\s*([-\d.]+)px\)/);
    const x = m ? parseFloat(m[1]) : 0;
    const y = m ? parseFloat(m[2]) : 0;
    const w = el.offsetWidth || 60;
    const h = el.offsetHeight || 60;
    minX = Math.min(minX, x - 30);
    minY = Math.min(minY, y - 30);
    maxX = Math.max(maxX, x + w + 120);
    maxY = Math.max(maxY, y + h + 40);
    return { el, x, y, w, h };
  });

  const pad = 28;
  const vx = Math.floor(minX - pad);
  const vy = Math.floor(minY - pad);
  const vw = Math.ceil(maxX - minX + pad * 2);
  const vh = Math.ceil(maxY - minY + pad * 2);

  const parts: string[] = [];
  parts.push(
    `<svg xmlns="http://www.w3.org/2000/svg" viewBox="${vx} ${vy} ${vw} ${vh}" width="${vw}" height="${vh}">`
  );
  parts.push(
    `<style>text{font-family:ui-monospace,SFMono-Regular,Menlo,Consolas,monospace;}</style>`
  );
  parts.push(`<rect x="${vx}" y="${vy}" width="${vw}" height="${vh}" fill="${bg}" />`);

  // 1. Copy all SVG wires & markers
  const edgePaths = Array.from(viewport.querySelectorAll(".react-flow__edge-path")) as SVGPathElement[];
  for (const p of edgePaths) {
    const d = p.getAttribute("d");
    if (!d) continue;
    const st = getComputedStyle(p);
    const stroke = resolveCssVars(p.style.stroke || st.stroke || wire, cs);
    const sw = p.style.strokeWidth || st.strokeWidth || "1.8";
    const dash = p.style.strokeDasharray || (st.strokeDasharray !== "none" ? st.strokeDasharray : "");
    parts.push(
      `<path d="${d}" fill="none" stroke="${stroke}" stroke-width="${sw}"${dash ? ` stroke-dasharray="${dash}"` : ""} stroke-linecap="round" stroke-linejoin="round" />`
    );
  }

  // Edge labels
  const edgeLabels = Array.from(viewport.querySelectorAll(".react-flow__edge-textwrapper")) as SVGGElement[];
  for (const g of edgeLabels) {
    const tf = g.getAttribute("transform") || "";
    const txtEl = g.querySelector("text");
    if (!txtEl) continue;
    const txt = txtEl.textContent?.trim();
    if (!txt) continue;
    const fill = resolveCssVars(txtEl.style.fill || muted, cs);
    parts.push(
      `<g transform="${tf}"><text text-anchor="middle" dominant-baseline="central" font-size="10" font-weight="700" fill="${fill}">${escapeXml(txt)}</text></g>`
    );
  }

  // 2. Copy nodes (junction dots, SVG symbols, text labels)
  for (const { el, x, y } of parsedNodes) {
    if (el.querySelector(".junc-dot")) {
      const dot = el.querySelector(".junc-dot") as HTMLElement;
      const fill = getComputedStyle(dot).backgroundColor || wire;
      parts.push(`<circle cx="${x + 5}" cy="${y + 5}" r="3.2" fill="${fill}" />`);
      continue;
    }

    const svg = el.querySelector("svg");
    if (svg) {
      const inner = resolveCssVars(svg.innerHTML, cs).replace(/currentColor/g, ink);
      const vb = svg.getAttribute("viewBox") || "0 0 52 36";
      const sw = svg.getAttribute("width") || "52";
      const sh = svg.getAttribute("height") || "36";
      const isVert = !!el.querySelector(".snode-vert");
      const sx = isVert ? x : x + Math.max(0, (el.offsetWidth - Number(sw)) / 2);
      const sy = isVert ? y : y + 24;
      parts.push(
        `<svg x="${sx}" y="${sy}" width="${sw}" height="${sh}" viewBox="${vb}" fill="none">${inner}</svg>`
      );
    }

    // Labels for vertical vs horizontal nodes
    const vertId = el.querySelector(".snode-vert-id")?.textContent?.trim();
    const vertVal = el.querySelector(".snode-vert-val")?.textContent?.trim();
    const para = el.querySelector(".snode-parasitic")?.textContent?.trim();
    if (vertId) {
      parts.push(`<text x="${x + 48}" y="${y + 24}" font-size="11" font-weight="700" fill="${ink}">${escapeXml(vertId)}</text>`);
      if (vertVal) {
        parts.push(`<text x="${x + 48}" y="${y + 38}" font-size="10.5" fill="${muted}">${escapeXml(vertVal)}</text>`);
      }
      if (para) {
        parts.push(`<text x="${x + 48}" y="${y + 51}" font-size="9.5" fill="${resolveCssVars("var(--ch1)", cs)}">${escapeXml(para)}</text>`);
      }
    } else {
      const topId = el.querySelector(".snode-id")?.textContent?.trim();
      const botVal = el.querySelector(".snode-label-bot")?.textContent?.trim();
      const cx = x + (el.offsetWidth || 78) / 2;
      if (topId) {
        const idColor = el.querySelector(".snode-logic")
          ? resolveCssVars("var(--ch4)", cs)
          : el.querySelector(".snode-ctrl")
            ? resolveCssVars("var(--ch2)", cs)
            : ink;
        parts.push(`<text x="${cx}" y="${y + 16}" text-anchor="middle" font-size="11" font-weight="700" fill="${idColor}">${escapeXml(topId)}</text>`);
      }
      if (botVal) {
        parts.push(`<text x="${cx}" y="${y + 72}" text-anchor="middle" font-size="10.5" fill="${muted}">${escapeXml(botVal)}</text>`);
      }
      if (para) {
        parts.push(`<text x="${cx}" y="${y + 85}" text-anchor="middle" font-size="9.5" fill="${resolveCssVars("var(--ch1)", cs)}">${escapeXml(para)}</text>`);
      }
    }
  }

  parts.push("</svg>");
  return parts.join("\n");
}

export function exportSchematicSvg(circuitName = "velopwl-schematic"): boolean {
  const svgStr = captureSchematicSvgString();
  if (!svgStr) return false;
  const blob = new Blob([svgStr], { type: "image/svg+xml;charset=utf-8" });
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = `${circuitName.replace(/[^a-zA-Z0-9_-]+/g, "_")}.svg`;
  a.click();
  URL.revokeObjectURL(url);
  return true;
}
