import { ModalDialog } from "./ModalDialog";

interface Props {
  open: boolean;
  onClose: () => void;
}

interface ShortcutGroup {
  title: string;
  items: Array<{ keys: string[]; label: string }>;
}

const GROUPS: ShortcutGroup[] = [
  {
    title: "画布与选择",
    items: [
      { keys: ["V"], label: "选择 / 拖拽模式" },
      { keys: ["P"], label: "探针模式（线=电压 · 件=电流）" },
      { keys: ["Shift", "拖拽"], label: "框选多个器件" },
      { keys: ["Delete"], label: "删除器件或断开选中的引脚分支" },
      { keys: ["G"], label: "切换 8 / 16 px 吸附网格" },
      { keys: ["方向键"], label: "移动选中器件或调整导线拐点" },
      { keys: ["Home"], label: "复位已聚焦的导线拐点" },
      { keys: ["Ctrl", "S"], label: "保存到我的工程" },
      { keys: ["Ctrl", "Z"], label: "撤销上一步编辑" },
      { keys: ["Ctrl", "Y"], label: "重做编辑" },
    ],
  },
  {
    title: "器件变换与复用",
    items: [
      { keys: ["R"], label: "选中器件顺时针旋转 90°" },
      { keys: ["X"], label: "水平镜像翻转" },
      { keys: ["Y"], label: "垂直镜像翻转" },
      { keys: ["Ctrl", "C"], label: "复制选中器件" },
      { keys: ["Ctrl", "V"], label: "粘贴到画布" },
      { keys: ["Ctrl", "D"], label: "在空位创建副本" },
    ],
  },
  {
    title: "视图分页与仿真",
    items: [
      { keys: ["1"], label: "仅原理图整页" },
      { keys: ["2"], label: "原理图 + 波形分屏" },
      { keys: ["3"], label: "波形 / 波特图独立整页" },
      { keys: ["R"], label: "运行 POP + AC 仿真（未选中器件时）" },
      { keys: ["?"], label: "打开快捷键速查" },
      { keys: ["Esc"], label: "关闭弹窗或取消选中" },
    ],
  },
  {
    title: "示波器与网格",
    items: [
      { keys: ["←", "→"], label: "平移波形时间窗" },
      { keys: ["↑", "↓"], label: "缩放波形时间窗" },
      { keys: ["双击"], label: "展开 / 折叠子电路宏模块" },
    ],
  },
];

export function ShortcutsDialog({ open, onClose }: Props) {
  return (
    <ModalDialog open={open} onClose={onClose} title="快捷键" subtitle="点击两个引脚或从一个引脚拖到另一个引脚即可连线" wide>
      <div className="kbd-grid">
        {GROUPS.map((g) => (
          <div key={g.title} className="kbd-group">
            <div className="kbd-group-title">{g.title}</div>
            <div className="kbd-list">
              {g.items.map((it) => (
                <div key={it.label} className="kbd-row">
                  <span className="kbd-label">{it.label}</span>
                  <span className="kbd-keys">
                    {it.keys.map((k, idx) => (
                      <span key={`${k}-${idx}`} className="kbd-seq">
                        {idx > 0 && <span className="kbd-plus">+</span>}
                        <kbd className="kbd-cap">{k}</kbd>
                      </span>
                    ))}
                  </span>
                </div>
              ))}
            </div>
          </div>
        ))}
      </div>
    </ModalDialog>
  );
}
