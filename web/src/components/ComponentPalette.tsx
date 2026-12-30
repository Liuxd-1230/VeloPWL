import { Plus } from "lucide-react";
import { PALETTE_ITEMS } from "../lib/circuitEdit";

interface ComponentPaletteProps {
  selectedId: string | null;
  onAddElement: (kind: string) => void;
  onGroundSelected: () => void;
}

export function ComponentPalette({
  selectedId,
  onAddElement,
  onGroundSelected,
}: ComponentPaletteProps) {
  const power = PALETTE_ITEMS.filter((p) => p.group === "power");
  const control = PALETTE_ITEMS.filter((p) => p.group === "control");
  const logic = PALETTE_ITEMS.filter((p) => p.group === "logic");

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
      </div>
    </aside>
  );
}
