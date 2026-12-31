import { useState } from "react";
import { Layers, Plus, Search, Trash2 } from "lucide-react";
import { PALETTE_ITEMS } from "../lib/circuitEdit";
import type { SavedSubcircuitMacro } from "../lib/subcircuits";

interface ComponentPaletteProps {
  selectedId: string | null;
  groundPin: string | null;
  macros: SavedSubcircuitMacro[];
  onAddElement: (kind: string) => void;
  onGroundSelected: () => void;
  onInstantiateMacro: (macro: SavedSubcircuitMacro) => void;
  onDeleteMacro: (id: string) => void;
}

export function ComponentPalette({
  selectedId, groundPin,
  macros,
  onAddElement,
  onGroundSelected,
  onInstantiateMacro,
  onDeleteMacro,
}: ComponentPaletteProps) {
  const [query, setQuery] = useState("");
  const filter = query.trim().toLowerCase();
  const items = PALETTE_ITEMS.filter(p =>
    [p.label, p.kind, p.description, p.prefix].some(v => v.toLowerCase().includes(filter)));
  const groups = [["power", "功率器件"], ["port", "网络与端口"], ["control", "模拟控制"], ["logic", "数字逻辑"]];

  return (
    <aside className="palette" aria-label="元件库">
      <div className="palette-head">元件库</div>
      <label className="part-search">
        <Search size={15} />
        <input type="search" placeholder="搜索元件" aria-label="搜索元件" value={query} onChange={e => setQuery(e.target.value)}
          onKeyDown={e => {
            if (e.nativeEvent.isComposing) return;
            if (e.key === "Escape") {
              e.preventDefault();
              if (query) setQuery("");
              else e.currentTarget.blur();
            }
            if (e.key === "Enter" && items.length === 1) onAddElement(items[0].kind);
          }} />
      </label>
      <div className="palette-body">
        <button
          type="button"
          className="btn btn-xs"
          style={{ width: "100%", marginBottom: 8 }}
          disabled={!groundPin}
          onClick={onGroundSelected}
          title={groundPin ? `将 ${selectedId} 的 ${groundPin} 接到参考地` : "请选择可接地且尚未接地的器件"}
        >
          接地 GND {groundPin ? `(${selectedId})` : ""}
        </button>

        {!items.length && <p className="muted">没有匹配的元件</p>}
        {groups.map(([key, label]) => {
          const matches = items.filter(p => p.group === key);
          if (!matches.length) return null;
          return <details key={key + Boolean(filter)} open={!!filter || key === "power" || key === "control"}>
            <summary className="palette-group">{label}</summary>
            <div className="palette-grid">
              {matches.map(item => (
                <button key={item.kind} type="button" draggable className="palette-item"
                  onDragStart={e => {
                    e.dataTransfer.effectAllowed = "copy";
                    e.dataTransfer.setData("application/x-velopwl-part", item.kind);
                  }}
                  onClick={() => onAddElement(item.kind)} title={item.description}>
                  <span className="part-mark">{item.prefix}</span><span>{item.label}</span><Plus size={14} />
                </button>
              ))}
            </div>
          </details>;
        })}
        <div className="palette-group" style={{ marginTop: 10 }}>
          子电路库 ({macros.length})
        </div>
        {macros.length === 0 ? (
          <div className="muted" style={{ fontSize: 10.5, lineHeight: 1.45 }}>
            框选 2 个以上元件 → 点顶部“封装子电路” → “存入库”即可跨图纸复用。
          </div>
        ) : (
          <div className="macro-list">
            {macros.map((m) => (
              <div key={m.id} className="macro-item">
                <button
                  type="button"
                  className="macro-add-btn"
                  onClick={() => onInstantiateMacro(m)}
                  title={`放置子电路 ${m.name} (${m.elements.length} 个元件 · 端口: ${m.externalPorts.join(", ")})`}
                >
                  <Layers size={11} />
                  <span>{m.name}</span>
                  <span className="muted numeric" style={{ marginLeft: "auto", fontSize: 10 }}>
                    {m.elements.length}件
                  </span>
                </button>
                <button
                  type="button"
                  className="icon-btn danger"
                  onClick={() => onDeleteMacro(m.id)}
                  title={`从子电路库移除 ${m.name}`}
                  aria-label={`删除子电路 ${m.name}`}
                >
                  <Trash2 size={11} />
                </button>
              </div>
            ))}
          </div>
        )}
      </div>
    </aside>
  );
}
