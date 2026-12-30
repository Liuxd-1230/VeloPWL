# VeloPWL

AI-native piecewise-linear power-electronics simulator (clean-room).

## Architecture

- crates/velopwl-ir — CircuitIR 0.1.0 schema, validation, diagnostics
- crates/velopwl-core — MNA, BE/TR PWL transient, POP shooting, Floquet AC sweep, closed-loop PWM blocks
- crates/velopwl-importer — plain-text SPICE/SIMPLIS import + Datasheet-to-PWL fitting
- crates/velopwl-mcp — MCP stdio server + headless CLI (6 tools)
- crates/velopwl-server — axum REST + WebSocket backend (REST /api/*, WS /ws/sim)
- web — Vite + React 19 + TypeScript + Tailwind + @xyflow/react + uPlot workbench

## Milestones

| Milestone | Status |
|---|---|
| m0 — workspace + CircuitIR schema + topology validation | PASS |
| m1 — PWL transient engine | PASS |
| m2 — POP + switching-circuit AC sweep | PASS |
| m3a — MCP stdio server + headless CLI | PASS |
| m3b — closed-loop voltage-mode PWM + importer + import_model | PASS |
| m4 — axum REST/WS + web EDA workbench | PASS |
| m5 — generic probes, Pulse/PWL/Sin/Vcvs/Vccs, efficiency & loss breakdown, closed-loop T(s), Boost RHPZ & load-step | PASS |

All gates: `cargo xtask gate m0` ... `cargo xtask gate m5`.

## MCP configuration (mcpServers)

{
  "mcpServers": { "velopwl": { "command": "D:\\funproject\\VeloPWL\\target\\release\\velopwl-mcp.exe", "args": [] } }
}

## Web workbench — one-command start

```powershell
cargo build --release -p velopwl-server
cd web; npm install; npm run build; cd ..
.\target\release\velopwl-server.exe --host 127.0.0.1 --port 3001 --static-dir web\dist
```

Open http://127.0.0.1:3001 after the server is listening (velopwl-server).
For dev: `npm run dev` in web (Vite proxies /api and /ws to 127.0.0.1:3001).
