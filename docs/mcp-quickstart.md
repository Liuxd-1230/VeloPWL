# VeloPWL MCP quickstart (M3-a)

## Build

    cargo build --release -p velopwl-mcp

Binary: target/release/velopwl-mcp.exe (Windows) or target/release/velopwl-mcp.

## MCP stdio protocol

Run with no arguments (or "serve") to start a newline-delimited JSON-RPC 2.0 MCP server:

    target/release/velopwl-mcp.exe
    target/release/velopwl-mcp.exe serve

stdout is reserved for JSON-RPC frames; logs/errors go to stderr.
Supported: initialize, notifications/initialized, ping, tools/list, tools/call.
Tools: validate_circuit, run_transient, run_pop, run_ac_bode, sweep_params, import_model.

## Claude Desktop

%APPDATA%\Claude\claude_desktop_config.json:

{
  "mcpServers": {
    "velopwl": {
      "command": "D:\\funproject\\VeloPWL\\target\\release\\velopwl-mcp.exe",
      "args": []
    }
  }
}

## Cursor

.cursor/mcp.json (or ~/.cursor/mcp.json):

{
  "mcpServers": {
    "velopwl": {
      "command": "D:\\funproject\\VeloPWL\\target\\release\\velopwl-mcp.exe",
      "args": []
    }
  }
}

## Codex

~/.codex/config.toml (Codex uses TOML; the equivalent mcpServers form is shown first):

{
  "mcpServers": {
    "velopwl": {
      "command": "D:\\funproject\\VeloPWL\\target\\release\\velopwl-mcp.exe",
      "args": []
    }
  }
}

# config.toml equivalent
[mcp_servers.velopwl]
command = "D:\\funproject\\VeloPWL\\target\\release\\velopwl-mcp.exe"
args = []

## Headless CLI smoke (stdout = one JSON object)

    velopwl-mcp validate  examples/m1_buck_12v5v_ccm.circuit.json
    velopwl-mcp transient examples/m1_buck_12v5v_ccm.circuit.json --max-points 200
    velopwl-mcp pop       examples/m1_buck_12v5v_ccm.circuit.json
    velopwl-mcp ac        examples/m1_buck_12v5v_ccm.circuit.json --f-start 10 --f-stop 50000 --ppd 60
    velopwl-mcp sweep     examples/m1_buck_12v5v_ccm.circuit.json --param Rload --values 5,10,20,50 --analysis pop

## Test from an MCP client

send {"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2024-11-05"}}
then {"jsonrpc":"2.0","method":"notifications/initialized"}
then {"jsonrpc":"2.0","id":2,"method":"tools/list"}
then {"jsonrpc":"2.0","id":3,"method":"tools/call","params":{"name":"run_pop","arguments":{"circuit":{...}}}}
