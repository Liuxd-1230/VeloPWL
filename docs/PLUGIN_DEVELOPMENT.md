# VeloPWL 社区插件开发指南（Plugin SDK v1）

VeloPWL 提供零 Rust 编译门槛、沙箱安全隔离的 **社区插件系统（Plugin SDK v1）**。任何开发者只需编写一个标准目录（含 `plugin.json` 与 JSON / JS / HTML 资源），即可为 VeloPWL 扩展电路模板、可复用宏模块、参数化计算命令与交互式 EDA 工具面板。

---

## 1. 插件目录与安装位置

- **用户插件目录**：`~/.velopwl/plugins/<plugin-id>/`（Windows 默认为 `C:\Users\<用户名>\.velopwl\plugins\<plugin-id>\`，OTA 自动升级时保留不被覆盖）
- **内置官方参考插件**：`<安装目录>/plugins/`（例如 `velopwl.cot-toolkit`、`velopwl.snubber-thermal`）
- **安装方式**：
  1. 在 VeloPWL 顶部工具栏点击 **`插件`** → **`安装与开发`**，上传 `.zip` 插件包或填写 GitHub Release `.zip` 链接一键安装；
  2. 或点击 **`一键生成插件脚手架`** 直接在 `~/.velopwl/plugins/<plugin-id>/` 创建可立即运行的开发模板。

---

## 2. `plugin.json` 清单规范

```json
{
  "id": "community.my-plugin",
  "name": "我的电源设计插件",
  "version": "1.0.0",
  "author": "Your Name",
  "description": "一句话说明插件用途",
  "category": "control",
  "homepage": "https://github.com/yourname/velopwl-my-plugin",
  "permissions": ["read_circuit", "edit_circuit", "run_simulation"],
  "contributes": {
    "templates": [
      {
        "id": "my_tpl",
        "name": "示例拓扑模板",
        "description": "一键载入完整 CircuitIR 电路",
        "file": "templates/demo.circuit.json"
      }
    ],
    "macros": [
      {
        "id": "my_macro",
        "name": "功能子模块",
        "description": "向当前画布追加一组元件与参数",
        "file": "macros/block.json"
      }
    ],
    "commands": [
      {
        "id": "my_cmd",
        "title": "参数化计算/综合命令",
        "description": "弹出参数表单，运行沙箱 JS 脚本并输出 Markdown + LaTeX 报告",
        "inputs": [
          { "key": "vin", "label": "输入电压 Vin (V)", "type": "number", "default": 12 }
        ],
        "script": "scripts/calc.js"
      }
    ],
    "panels": [
      {
        "id": "my_panel",
        "title": "自定义交互式面板",
        "description": "在沙箱 iframe 中渲染自定义 HTML/JS UI",
        "entry": "ui/index.html"
      }
    ]
  }
}
```

---

## 3. `window.VeloPWL` Plugin SDK v1 API

在 `ui/index.html` 中引入 `<script src="/api/plugins/sdk.js"></script>`，或在 `scripts/*.js` 中实现 `window.VeloPWLCommand = async function (inputs, api) { ... }`，即可安全调用以下接口：

| 方法 | 说明 |
|---|---|
| `await api.getContext()` | 获取当前 `{ circuit, metrics, stability }` 实时上下文 |
| `await api.getCircuit()` | 获取当前画布的完整 `CircuitIR` JSON |
| `await api.loadCircuit(circuitIr)` | 将新电路载入画布并自动触发仿真 |
| `await api.addElements(elements, params?)` | 向当前画布追加元件数组（自动支持别名与默认值归一）并可选写入 `$Param` |
| `await api.setParameter(name, value)` | 修改当前电路参数并实时同步波形 |
| `await api.runSimulation(mode?)` | 触发 `"all" \| "pop" \| "transient" \| "ac"` 仿真 |
| `await api.notify(message)` | 在工作台展示操作提示 |

---

## 4. 打包与分享给社区

将包含 `plugin.json` 的目录压缩为 `.zip`（支持顶层直接含 `plugin.json` 或单层子目录包裹 `plugin.json`），发布到 GitHub Releases 即可供社区用户通过 **插件中心 → 安装** 一键安装。
