import { Layers, Plus, Trash2 } from "lucide-react";
import { PALETTE_ITEMS } from "../lib/circuitEdit";
import type { SavedSubcircuitMacro } from "../lib/subcircuits";

interface ComponentPaletteProps {
  selectedId: string | null;
  macros: SavedSubcircuitMacro[];
  onAddElement: (kind: string) => void;
  onGroundSelected: () => void;
  onInstantiateMacro: (macro: SavedSubcircuitMacro) => void;
  onDeleteMacro: (id: string) => void;
}

export function ComponentPalette({
  selectedId,
  macros,
  onAddElement,
  onGroundSelected,
  onInstantiateMacro,
  onDeleteMacro,
}: ComponentPaletteProps) {
  const power = PALETTE_ITEMS.filter((p) => p.group === "power");
  const control = PALETTE_ITEMS.filter((p) => p.group === "control");
  const logic = PALETTE_ITEMS.filter((p) => p.group === "logic");
  const ports = PALETTE_ITEMS.filter((p) => p.group === "port");

  return (
    <aside className="palette" aria-label="元件库">
      <div className="palette-head">元件库</div>
      <div className="palette-body">
        <button
          type="button"
          className="btn btn-xs"
          style={{ width: "100%", marginBottom: 8 }}
          disabled={!selectedId}
          onClick={onGroundSelected}
          title="将当前选中元件的负端接到参考地 gnd（自动切换为竖直接地符号）"
        >
          接地 GND {selectedId ? `(${selectedId})` : ""}
        </button>

        <div className="palette-group">功率器件</div>
        <div className="palette-grid">
          {power.map((item) => (
            <button
              key={item.kind}
              type="button"
              className="palette-item"
              onClick={() => onAddElement(item.kind)}
              title={item.description}
            >
              <Plus size={11} />
              <span>{item.label}</span>
            </button>
          ))}
        </div>

        <div className="palette-group" style={{ marginTop: 10 }}>
          网络标号 / 端口
        </div>
        <div className="palette-grid">
          {ports.map((item) => (
            <button
              key={item.kind}
              type="button"
              className="palette-item port"
              onClick={() => onAddElement(item.kind)}
              title={item.description}
            >
              <Plus size={11} />
              <span>{item.label}</span>
            </button>
          ))}
        </div>

        <div className="palette-group" style={{ marginTop: 10 }}>
          模拟控制
        </div>
        <div className="palette-grid">
          {control.map((item) => (
            <button
              key={item.kind}
              type="button"
              className="palette-item ctrl"
              onClick={() => onAddElement(item.kind)}
              title={item.description}
            >
              <Plus size={11} />
              <span>{item.label}</span>
            </button>
          ))}
        </div>

        <div className="palette-group" style={{ marginTop: 10 }}>
          数字逻辑门
        </div>
        <div className="palette-grid">
          {logic.map((item) => (
            <button
              key={item.kind}
              type="button"
              className="palette-item logic"
              onClick={() => onAddElement(item.kind)}
              title={item.description}
            >
              <Plus size={11} />
              <span>{item.label}</span>
            </button>
          ))}
        </div>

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
