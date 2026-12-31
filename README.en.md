# VeloPWL

[简体中文](./README.md) | **English**

VeloPWL is a piecewise-linear power electronics simulator. Edit circuits, inspect steady-state and transient waveforms, and check compensator designs in a React workbench backed by Rust and WebAssembly.

**v0.6.1** · [Windows x64 installer](https://github.com/Liuxd-1230/VeloPWL/releases/download/v0.6.1/VeloPWL-Setup-v0.6.1-windows-x86_64.exe) · [Portable ZIP](https://github.com/Liuxd-1230/VeloPWL/releases/download/v0.6.1/VeloPWL-v0.6.1-windows-x86_64.zip) · [SHA-256 checksums](https://github.com/Liuxd-1230/VeloPWL/releases/download/v0.6.1/SHA256SUMS.txt) · [Release notes](https://github.com/Liuxd-1230/VeloPWL/releases/tag/v0.6.1)

> **Source-available (non-commercial use only)**: VeloPWL is licensed under the **VeloPWL Non-Commercial Software License (v1.0)** — see [LICENSE](./LICENSE). Free for personal, academic, and non-commercial research use. **Commercial use is strictly prohibited** without explicit written authorization.

![VeloPWL · Buck 12 V → 5 V](docs/workbench.png)

SIMPLIS and SIMetrix are trademarks of their respective owners. Format references imply neither endorsement nor full compatibility.

---

## Try 0.6.1

Open **Buck 12V→5V CCM** and click **Run** (运行) to inspect `v(vout)` and `i(L1)` in the scope. Editing and simulation work without a model.

| Task | How to try it |
| --- | --- |
| Organize a schematic | Pin the components you want to keep in place, then click **Rearrange** (重排). This resets manual wire routes and can be undone. |
| Group components with the Agent | Configure a model that supports tool calls under **Agent → 模型 & MCP**. Ask “Group L1 and C1 in an output filter region and preserve all connections.” Compare the draft (对照) before applying or discarding it. |
| Resume a conversation | Switching schematics keeps the chat open. Use the history icon to reopen or delete a chat, or **＋** to start another. Schematics created by the Agent save as separate projects. |
| Inspect token usage | Click the chart icon below the input to toggle context, cache hit rate, input and output. Missing metrics show “—”. You can set a context limit manually. |

**Steady-state tuning preview** — Open 稳态调参, select duty ratio `D`, enter bounds of `0.3–0.6`, a Vout range of `5.00–5.15 V` and a peak-to-peak ripple limit of `5 mV`, then send. The local POP solver checks each trial before you can apply a passing draft. This mode tunes one parameter and checks steady-state targets at a single operating point.

[Chat, usage and draft review (Chinese)](./docs/agent-drafts.md) · [Regions, pinning and routing (Chinese)](./docs/schematic-regions.md)

## Key Capabilities

### 1. High-Speed PWL Power-Electronics Solver (`velopwl-core`)
- **Event-Driven PWL Transient Engine**: Modified Nodal Analysis (MNA) with Backward Euler / Trapezoidal integration,  switching & diode-crossing event bracketing, and multi-diode LCP active-set resolution.
- **Periodic Operating Point (POP)**: Damped Newton shooting to estimate steady state, supporting configurable multi-cycle display (default 5 switching periods) and  Floquet monodromy matrix extraction.
- **Direct Switching-Circuit AC Sweep**: Sampled-data / Floquet small-signal linearization for open-loop control-to-output $G_{vd}(s)$, closed-loop reference-to-output $G_{vr}(s)$, and closed-loop open-loop gain $T(s)$ with high-SNR bidirectional phase unwrapping.
- **Quantitative Stability & Dynamic Health Analyzer**: Floquet eigenvalue spectrum $|\lambda|_{\max}$, dominant damping ratio $\zeta$, period-doubling / subharmonic oscillation detection ($\lambda \to -1$), per-cycle multi-toggle chattering diagnostics, and RHPZ detection.
- **Physical Device Fidelity**:
  - Capacitor native **ESR & ESL** parasitics; Inductor native **DCR** & smooth core **soft saturation** (`i_sat`, `l_sat`).
  - MOSFET/Switch **switching overlap & $C_{\text{oss}}$ dynamic loss** (`t_rise`, `t_fall`, `c_oss` → `loss_breakdown.switch_sw_w`).
  - 4-port coupled **Transformer** (`n_ratio`, `lm`, `lk`, `dcr`), branch current sense `i(dev)`, complementary **Deadtime** driver (`t_dead`), and 7 digital logic gates (`and`, `or`, `nand`, `nor`, `xor`, `not`, `sr_latch`).
- **Unified Type I / II / III Compensator Module (`Element::Compensator`)**:
  - Single schematic block (`vref+`, `vfb−` → `out`) implementing A-stable 1/2/3-stage cascade state-space dynamics with anti-windup saturation.
  - Built-in **Venable K-Factor** auto-synthesis and  inverting Op-Amp RC network BOM calculation (`R1`, `R2`, `R3`, `C1`, `C2`, `C3`).
- **Parallel Analysis Engines (`rayon`)**:
  - Parameter sweeps (`sweep_params`), **Monte Carlo** tolerance & worst-case yield analysis (`run_monte_carlo`), Hann-windowed **Radix-2 FFT** (DC, $f_1$, THD%, $f_1/2$ subharmonic spur), waveform A/B measurement, and multi-parameter **design optimization** (`optimize_design`).

### 2. Modern Web EDA Workbench (`web/` + `velopwl-server`)
- **CAD-Grade Free-Drawing Schematic Editor**:
  - Rotate (`R` 90°), Horizontal/Vertical Mirror (`X`/`Y`), 16px Snap-to-Grid, Marquee Box-Select (`Shift+drag` or Box-Select toggle), Alignment & Equal Distribution (`left`, `top`, `center-x/y`, `dist-x/y`), Batch Move, Copy/Paste (`Ctrl+C`/`Ctrl+V`, `Ctrl+D`), and Batch Delete (`Delete`).
  - **Wireless Net Labels & Global Power Ports (`Element::NetLabel`)**: Place `Flag`, `VCC`, `GND`, `IN`, `OUT` ports to connect distant nodes cleanly without cross-canvas wires.
  - **Smart Obstacle-Avoiding, Track-Allocated Orthogonal Routing (`autoRouter.ts` + `OrthogonalEdge`)**: Sugiyama barycenter control-stage ordering, dedicated non-overlapping Central & Lower routing corridors (`16px` track spacing), automatic SVG bridge jump arcs at perpendicular different-net crossings, one-click **Rearrange** (重排), plus manual draggable midpoint handles (`wireOffsets`).
  - **Hierarchical Subcircuit Macro Packaging**: Group 2+ selected elements into a collapsible IC macro block with auto-derived boundary ports (double-click to expand/collapse, ungroup, or save into the local **Subcircuit Library** for cross-schematic reuse) while keeping simulation on a flattened netlist.
  - **Bidirectional SIMetrix/SIMPLIS (`.sxsch` / `.sxcmp` / `.wxsch`) & SPICE/LTspice Export**: Import real SIMetrix/SIMPLIS schematics & `.sxcmp` component modules (supporting both `Netnames` and geometric wire Union-Find reconstruction + automatic parallel-cap ESR regularization), and export to `.sxsch`, `.sxcmp`, `.wxsch`, SPICE `.cir`, or LTspice `.asc` (`export_netlist`).
  - Crisp vertical-GND shunt symbols, T-junction solder dots, 28+ power/port/control/logic symbols, Undo/Redo, SVG vector export, and local project library.
- **Spec-to-Circuit Power Design Wizard & Engineering Review Reports**:
  - Enter electrical specs (`Vin / Vout / Iout / fsw / Ripple / Phase Margin / Load Step`) → automatically selects topology (`Buck`/`Boost`/`Flyback`), sizes $L/C/\text{ESR}/\text{DCR}$, synthesizes closed-loop Type II/III compensation + Op-Amp RC BOM, and runs full POP + Bode + Stability + Load Step + Monte Carlo sign-off (`synthesize_converter`).
  - One-click **Engineering Design Review Report** (`generate_design_report`) exporting both Markdown (`.md`) and self-contained print-ready HTML/PDF with embedded schematic SVG, sign-off scorecard, and power + RC BOMs.
- **Multi-Pane Oscilloscope, Bode & Stability Dock**:
  - Split/merge synchronized `uPlot` panes, voltage/current/signal probe tool (`P`), waveform math calculator (`ƒx`), A/B dual cursors, FFT spectrum view, and CSV export.
  - **Interactive Bode Pole-Zero Designer & Live Op-Amp RC Preview**: Secondary menu in the Bode tab supporting Type I/II/III switching, clicking directly on the Bode plot to place `f_ugf / fz1 / fp1 / fz2 / fp2`, live green dashed overlay of predicted compensated loop gain $T_{\text{new}}(s)$, live SVG Op-Amp RC circuit & component value preview, and one-click Apply to the schematic's single `COMP` module.
  - **POP-Seeded Dynamic Step Verifier**: POP-seeded Load Step & Line Step transient test with automated undershoot, overshoot, settling time, recovery excursion, and peak inductor current metrics.

---

## Quick Start

### Windows installation and updates

Run the installer above or extract the entire portable ZIP and launch `VeloPWL.exe`.

- Installs cleanly per-user into `%LOCALAPPDATA%\VeloPWL` (no admin/UAC required) with Start Menu & optional Desktop shortcuts and uninstaller.
- In-app updates require a pinned Ed25519 key and a valid signature binding the platform, version and ZIP digest. Use manual installation for builds without a key or a verified signature.
- Build a release installer locally: `pwsh -File packaging/build-release.ps1` (produces `.exe` installer, portable `.zip`, `manifest.json`, and `SHA256SUMS.txt` under `dist-release/`).

### Build from source

#### Windows PowerShell

Install Rust, Node.js 20+ and npm.

```powershell
cargo build --release -p velopwl-server -p velopwl-mcp
rustup target add wasm32-unknown-unknown
npm --prefix web ci
npm --prefix web run build
.\target\release\velopwl-server.exe --host 127.0.0.1 --port 3001 --static-dir web\dist
```

Open `http://127.0.0.1:3001` once `velopwl-server` prints `VELOPWL_SERVER_LISTENING`.

For frontend hot-reload development: run `npm run dev` inside `web/` (Vite proxies `/api` and `/ws` to `127.0.0.1:3001`).

#### Linux / macOS

Install Rust, Node.js 20+ and npm. On macOS install Xcode Command Line Tools. On Ubuntu install the GTK and WebKitGTK development packages shown below.

```sh
# Ubuntu only
sudo apt-get install build-essential pkg-config libgtk-3-dev libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev
# Linux / macOS
rustup target add wasm32-unknown-unknown
npm --prefix web ci
npm --prefix web run build
cargo build --release -p velopwl-desktop -p velopwl-server -p velopwl-mcp
./target/release/VeloPWL
# Browser
./target/release/velopwl-server --host 127.0.0.1 --port 3001 --static-dir web/dist
```

### Built-in Agent and external MCP clients

The built-in Agent edits a private draft via `/api/agent/pi/stream`. Model settings accept environment variable references such as `$OPENAI_API_KEY`. When you use a remote model, the selected provider receives your instruction, recent chat context and relevant circuit data. The browser stores up to 160 recent messages per conversation locally for the current origin. Reloading restores chat history. Pending drafts live only in memory.

External MCP clients can edit the live canvas directly. If an incoming change conflicts with unsaved local edits, you can accept or ignore it.

#### MCP Configuration (`mcpServers` — 29 Tools)

Add the following to your MCP client configuration (set `VELOPWL_SERVER_URL` so MCP commands draw and simulate live on the open web canvas):

```json
{
  "mcpServers": {
    "velopwl": {
      "command": "%LOCALAPPDATA%\\VeloPWL\\velopwl-mcp.exe",
      "args": [],
      "env": {
        "VELOPWL_SERVER_URL": "http://127.0.0.1:3001"
      }
    }
  }
}
```

> When building from source, replace `command` with `<repo>/target/release/velopwl-mcp.exe` (or copy the auto-detected path directly from `Agent → Model & MCP` in the UI).

**MCP tools (29)**

- **Live Canvas & Schematic (13)**: `get_schematic`, `new_schematic`, `set_schematic`, `add_element`, `update_element`, `remove_element`, `transform_element`, `manage_subcircuit`, `set_regions`, `connect_pins`, `add_port`, `set_parameter`, `run_simulation`
- **Simulation, Design & Export (16)**: `validate_circuit`, `run_pop`, `run_transient`, `run_ac_bode`, `sweep_params`, `analyze_stability`, `run_monte_carlo`, `design_compensator`, `run_fft_spectrum`, `measure_waveform`, `optimize_design`, `run_step_response`, `synthesize_converter`, `generate_design_report`, `export_netlist`, `import_model`

---

## Workspace Architecture

- `crates/velopwl-ir` — CircuitIR 0.1.0 data model, JSON Schema snapshot, topology validation, and live IR editing operations.
- `crates/velopwl-core` — MNA, BE/TR PWL transient solver, POP shooting, Floquet AC sweep, stability analyzer, Monte Carlo engine, Type I/II/III compensator synthesis, FFT, and parallel optimizer.
- `crates/velopwl-importer` — Plain-text SPICE/SIMPLIS netlist importer + Datasheet-to-PWL fitting.
- `crates/velopwl-mcp` — MCP stdio server (`JSON-RPC 2.0`) + headless CLI (**29 tools** with automatic live canvas forwarding to `velopwl-server`).
- `crates/velopwl-server` — Axum REST + WebSocket backend (`/api/*`, `/ws/sim`, live canvas bridge `/api/canvas/tool`).
- `web` — Vite + React 19 + TypeScript + `@xyflow/react` + `uPlot` EDA workbench.
- `xtask` — Automated verification gates (`m0` through `m9`) and schema generator.

---

## Built-in Example Circuits (`examples/`)

| Example | Topology & Highlights |
|---|---|
| `m1_buck_12v5v_ccm` | 12V → 5V Open-Loop Buck (CCM) |
| `m1_buck_12v5v_dcm` | 12V → 5V Open-Loop Buck (DCM) |
| `m3b_buck_closed_loop` | 12V → 5V Closed-Loop Voltage-Mode Buck |
| `m5_boost_12v24v_ccm` | 12V → 24V Boost CCM (RHPZ phase drop & efficiency breakdown) |
| `m5_buck_load_step` | Closed-Loop Buck with native C ESR/ESL, L DCR & pulsed load step |
| `m7_flyback_48v12v_ccm` | 48V → 12V Isolated Flyback CCM with 4-port coupled Transformer |
| `m7_buck_pcmc_slope` | 12V → 7.5V Peak Current-Mode Control (PCMC) with tunable slope compensation (`$Mslope`) |
| `m8_sync_buck_12v3v3_deadtime` | 12V → 3.3V Synchronous Buck with complementary 80 ns Deadtime driver & body diode |
| `m9_buck_type3_compensator` | 12V → 5V Closed-Loop Buck with unified `COMP1` Type III module, switching loss & saturating inductor |

---

## Verification Milestones

| Milestone | Scope | Status |
|---|---|---|
| `m0` | Workspace skeleton + CircuitIR 0.1.0 schema + topology validation | PASS |
| `m1` | Event-driven PWL transient engine | PASS |
| `m2` | POP shooting + switching-circuit direct AC sweep | PASS |
| `m3a` | MCP stdio server + headless CLI | PASS |
| `m3b` | Closed-loop voltage-mode PWM + SPICE/Datasheet importer (`import_model`) | PASS |
| `m4` | Axum REST/WS backend + Web EDA workbench | PASS |
| `m5` | Generic probes, Pulse/PWL/Sin/VCVS/VCCS, efficiency & loss breakdown, closed-loop $T(s)$, Boost RHPZ & load step | PASS |
| `m7` | 4-port coupled Transformer (Flyback), branch current sense `i(dev)`, PCMC slope compensation, A/B cursors & CSV export | PASS |
| `m8` | Complementary Deadtime driver (Sync Buck), parallel Monte Carlo yield engine, Radix-2 FFT & vector SVG export | PASS |
| `m9` | Unified Type I/II/III Compensator + interactive Bode pole-zero RC designer, saturating inductor, switching/$C_{\text{oss}}$ loss, unified Human/AI tools (`design_compensator`, `run_fft_spectrum`, `measure_waveform`, `optimize_design`) | PASS |
| `m10` | Zero-startup POP-seeded Load Step & Line Step transient verifier (`run_step_response`) + 4-tab Analysis Dialog | PASS |
| `m11` | CAD-grade schematic editor (rotate/mirror, marquee multi-select, copy/paste, NetLabel/Power ports, orthogonal wire waypoint drag, collapsible hierarchical Subcircuit macros + local library, 25 unified MCP/Agent tools) | PASS |
| `m12` | Spec-to-Circuit Power Design Wizard + Markdown/HTML-PDF Review Reports, CAD alignment/distribution, Sugiyama + track-allocated corridor orthogonal router with bridge arcs, bidirectional SIMetrix/SIMPLIS (`.sxsch`/`.sxcmp`/`.wxsch`) & SPICE/LTspice export, OS env-var API key auto-detection proxy, 29 MCP tools | PASS |

Run any verification gate via `cargo xtask gate m0` ... `cargo xtask gate m9`.

---

## License

Copyright (c) 2026 VeloPWL Contributors.  
This project is licensed under the **VeloPWL Non-Commercial Software License (v1.0)** ([LICENSE](./LICENSE)).

- **Allowed**: Personal study, academic teaching, scientific research, and non-commercial modification/redistribution with attribution and license retention.
- **Not Allowed**: Any commercial use, commercial product integration, paid consulting deliverables, or commercial SaaS hosting without prior written permission from the copyright holders.
