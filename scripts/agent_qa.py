"""Exercise the real Pi SSE endpoint with an isolated workspace and local model.

Run after cargo build --release -p velopwl-server and the web build.
Pass --serve to keep the fixture available for manual browser tests.
"""
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from threading import Thread
import json
import os
import secrets
import socket
import subprocess
import sys
import tempfile
import time
import urllib.request

REGIONS = {"regions": [{"id": "filter", "name": "输出滤波", "members": ["L1", "C1"]}]}
INVALID = {"elements": [{"id":"R1","kind":"resistor","p":"a","n":"b","r":10}],
           "nodes":["a","b","gnd"],"analyses":[]}
RELATIVE = {"id":"L1","anchor":"S1","direction":"below"}
TOOLS = {
    "newpage": ("new_schematic", {"template":"buck_ol","name":"Agent Buck"}),
    "find_placement": ("find_placement", RELATIVE),
    "place_relative": ("place_relative", RELATIVE),
    "optimize_layout": ("optimize_layout", {}),
    "pin_violation": ("transform_element", {"id":"L1","x":96,"y":320}),
    "nested": ("run_ptc", {"code": "velopwl.call('run_simulation',{mode:'pop'}); return {converged:false};"}),
    "sim": ("run_simulation", {"mode": "pop"}),
    "disabled": ("run_ptc", {"code": "return 42;"}),
    "ptc": ("run_ptc", {"code": "return 42;"}),
    "fail": ("run_ptc", {"code": "velopwl.newSchematic('blank','partial'); throw new Error('intentional');"}),
    "invalid": ("set_schematic", {"circuit": INVALID}),
    "multi": ("run_ptc", {"code": "velopwl.call('transform_element',{id:'L1',x:560,y:64}); return velopwl.call('set_regions',"+json.dumps(REGIONS)+");"}),
}


class LocalModel(BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_POST(self):
        payload = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        messages = payload["messages"]
        prompt = next(m["content"] for m in reversed(messages) if m["role"] == "user")
        if prompt in ("retry", "busy") and messages[-1]["role"] == "tool":
            if prompt == "busy" or not getattr(self.server, "retried", False):
                self.server.retried = True
                self.send_response(503)
                self.send_header("Retry-After", "1")
                self.end_headers()
                return
        if payload["tools"][0]["function"]["name"] == "try_parameter":
            assert len(payload["tools"]) == 1
            prompt = json.loads(messages[1]["content"])["task"]
            turn = sum(m["role"] == "tool" for m in messages)
            if prompt == "pause" and not turn:
                time.sleep(8)
            name = "set_regions" if prompt == "wrong_tool" and not turn else "try_parameter"
            value = {"bounds":1.2,"wrong_type":"0.44","fix":0.42}.get(prompt,.44) if not turn else .44
            if prompt == "budget":
                value = .31 + turn*.01
            delta = {"tool_calls":[dict(index=0,id=str(turn),function=dict(name=name,arguments=json.dumps({"value":value})))]}
            if prompt == "lie" or (prompt in ("ripple","interpolate") and turn):
                delta = {"content":"已达标"}
        elif prompt in ("v2cot_repair","v2cot_unresolved","v2cot_nested","v2cot_fresh"):
            step = sum(m["role"] == "tool" for m in messages)
            circuit = Path("examples/v2cot_buck_12v5v.circuit.json").read_text("utf8")
            actions = [("new_schematic",dict(template="blank",name="V²-COT")),
                       ("run_simulation",dict(mode="pop")),
                       ("run_ptc",dict(code="return {solver_checks:{pop:true},converged:true};")),
                       ("get_schematic",{})]
            if prompt=="v2cot_repair":
                actions.extend([("run_ptc",dict(code="return velopwl.setSchematic("+circuit+");")),
                                ("run_ptc",dict(code="return velopwl.runPop();"))])
            if prompt=="v2cot_nested":
                actions=[("run_ptc",dict(code="velopwl.newSchematic('blank','test');velopwl.runPop();"
                    +"velopwl.setSchematic("+circuit+");return velopwl.runPop();"))]
            if prompt=="v2cot_fresh":
                actions[2]=("new_schematic",dict(template="blank",name="divider"))
            delta={"content":"检查已结束。"}
            if step<len(actions):
                name,args=actions[step]
                delta={"tool_calls":[dict(index=0,id="s"+str(step),function=dict(name=name,arguments=json.dumps(args)))]}
        elif messages[-1]["role"] == "tool" and prompt != "repeat":
            if prompt == "slow":
                time.sleep(10)
            delta = {"content":"检查已结束。"}
            if prompt == "repair" and messages[-1]["tool_call_id"] == "one":
                result = json.loads(messages[-1]["content"])
                if result.get("geometry", {}).get("blocked") and not result["ok"]:
                    delta = {"tool_calls":[dict(index=0, id="fix", function=dict(name="transform_element",
                        arguments=json.dumps({"id":"L1","x":512,"y":56})))]}
        else:
            name, args = TOOLS.get("multi" if prompt=="repair" else prompt, ("set_regions", REGIONS))
            call = dict(index=0, id="one", function=dict(name=name, arguments=json.dumps(args)))
            if prompt == "malformed":
                call["function"]["arguments"] = '{"regions":'
            if prompt == "object_args":
                call["function"]["arguments"] = args
            delta = {"tool_calls":[call]}
            if prompt == "duplicate_write":
                delta["tool_calls"].append(dict(call, index=1, id="different"))
            if prompt == "duplicate":
                delta["tool_calls"].append(dict(call, index=1))
            if prompt == "partial":
                name, args = TOOLS["fail"]
                delta["tool_calls"].append(dict(index=1, id="two", function=dict(name=name, arguments=json.dumps(args))))
        reason = "stop" if "content" in delta else "tool_calls"
        if prompt == "truncated" and reason == "stop":
            reason = "length"
        event = {"choices":[dict(delta=delta, finish_reason=reason)]}
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.end_headers()
        try:
            if reason == "stop" and prompt == "corrupt":
                self.wfile.write(b'data: {"choices":bad}\n\n')
            if reason == "stop" and prompt == "cut":
                self.wfile.write(b'data: {"choices":[{"delta":{"content":"partial"}}]}\n\n')
                return
            stats={"choices":[],"usage":{"prompt_tokens":1200,"completion_tokens":66,
                "prompt_tokens_details":{"cached_tokens":900},"context_window":64000}}
            extra="data: "+json.dumps(stats)+"\n\n" if payload.get("stream_options",{}).get("include_usage") else ""
            self.wfile.write(("data: "+json.dumps(event)+"\n\n"+extra+"data: [DONE]\n\n").encode())
        except OSError:
            pass


def exercise(url, token, config):
    def post(path, payload):
        req = urllib.request.Request(url+"/api/"+path, json.dumps(payload).encode(),
            {"Authorization":"Bearer "+token, "Content-Type":"application/json"})
        with urllib.request.urlopen(req, timeout=15) as response:
            return response.read().decode()

    def live():
        return json.loads(post("canvas/tool", {"name":"get_schematic"}))["circuit"]

    base = json.loads(Path("examples/m1_buck_12v5v_ccm.circuit.json").read_text("utf8"))
    original = live()
    for prompt in ["ptc", "fail", "invalid", "multi", "truncated", "sim", "disabled", "partial", "nested", "malformed", "object_args"]:
        body = post("agent/pi/stream", dict(**config, prompt=prompt, circuit=base,
                    request_id=prompt, max_turns=2, ptc_mode=prompt!="disabled"))
        events = [json.loads(line[5:]) for line in body.splitlines() if line.startswith("data:")]
        result = next(e for e in events if e["type"] == "tool_execution_end")
        assert result["ok"] == (prompt not in ["fail","invalid","disabled","malformed"]), result
        assert live() == original, prompt
        if prompt=="ptc":
            usage=[e["stats"] for e in events if e["type"]=="usage"]
            assert usage==[dict(input=1200,output=66,cached=900,capacity=64000)]*2,usage
        if prompt == "nested":
            assert result["converged"] is True, result
        if prompt == "sim":
            assert result["converged"] and "Vout" in result["summary"], result
        if prompt in ("truncated", "partial"):
            assert events[-1]["type"] == "error" and not any(e.get("proposal") for e in events)
        else:
            assert events[-1]["request_id"] == prompt
            proposal = events[-1]["proposal"]
            if prompt == "multi":
                assert proposal["valid"] and proposal["changed"] == ["layout", "regions"], proposal
            elif prompt == "object_args":
                assert proposal["changed"] == ["regions"]
            elif prompt == "invalid":
                assert not proposal["valid"] and proposal["diagnostics"]
            else:
                assert proposal is None
        print("PASS", prompt, flush=True)


    for prompt in ["retry","busy","corrupt","cut","repeat","duplicate","duplicate_write"]:
        body = post("agent/pi/stream", dict(**config, prompt=prompt, circuit=base,
                    request_id=prompt, max_turns=5))
        events = [json.loads(line[5:]) for line in body.splitlines() if line.startswith("data:")]
        names = [ev["type"] for ev in events]
        assert names.count("retrying") == int(prompt in ("retry","busy")), names
        assert names.count("tool_execution_start") == {"repeat":1,"duplicate":0}.get(prompt,1), names
        if prompt == "retry":
            assert events[-1]["proposal"]["changed"] == ["regions"], events[-1]
        else:
            assert "error" in names and not any(e.get("proposal") for e in events), names
        assert live() == original
        print("PASS",prompt,flush=True)

    payload = dict(**config, prompt="repair", circuit=base, request_id="repair", max_turns=3, geometry_checks=True)
    req = urllib.request.Request(url+"/api/agent/pi/stream", json.dumps(payload).encode(),
        {"Authorization":"Bearer "+token, "Content-Type":"application/json"})
    checks = []
    with urllib.request.urlopen(req, timeout=12) as response:
        for line in response:
            if not line.startswith(b"data:"):
                continue
            event = json.loads(line[5:])
            if event["type"] == "geometry_check":
                proposal = event["proposal"]
                conflict = proposal["circuit"]["layout"]["L1"]["x"] == 560
                checks.append(conflict)
                post("agent/pi/check", dict(ticket=event["ticket"], report={"blocked":conflict}))
    assert checks == [True, False], checks
    assert event["type"] == "agent_end" and event["proposal"]["changed"] == ["regions"], event
    assert live() == original
    print("PASS repair after collision", flush=True)

    for op in ["find_placement","place_relative","optimize_layout","pin_violation"]:
        circuit = json.loads(json.dumps(base))
        if op == "pin_violation":
            circuit["layout"]["L1"]["pinned"] = True
        payload = dict(**config, prompt=op, circuit=circuit, request_id=op, max_turns=2, geometry_checks=True)
        req = urllib.request.Request(url+"/api/agent/pi/stream", json.dumps(payload).encode(),
            {"Authorization":"Bearer "+token, "Content-Type":"application/json"})
        moves = [{"id":"L1","x":192,"y":184}]
        with urllib.request.urlopen(req, timeout=12) as response:
            for line in response:
                if not line.startswith(b"data:"):
                    continue
                event = json.loads(line[5:])
                if event["type"] == "geometry_check":
                    report = {"blocked":False}
                    if event.get("placement"):
                        assert event["placement"]["name"] == op
                        if op == "find_placement":
                            report["candidates"] = [{"moves":moves}]
                        else:
                            report["moves"] = moves
                    post("agent/pi/check", dict(ticket=event["ticket"],report=report))
                if event["type"] == "tool_execution_end":
                    assert event["ok"] == (op != "pin_violation"), event
        assert event["type"] == "agent_end", event
        if op in ["find_placement","pin_violation"]:
            assert not event["proposal"]
        else:
            assert event["proposal"]["changed"] == ["layout"]
            assert event["proposal"]["circuit"]["layout"]["L1"]["x"] == 192
        assert live() == original
        print("PASS",op,flush=True)

    for prompt in ("bounds","wrong_type","wrong_tool","fix","interpolate","lie","budget","initial","resume","bad_resume","ripple","no_output"):
        target = dict(param="D",lower=.3,upper=.6,v_min=5,v_max=5.15,ripple_mv=5)
        if prompt=="interpolate":
            target.update(v_min=4.99,v_max=5.01)
        if prompt=="initial":
            target.update(v_min=4.7,v_max=4.9)
        if prompt=="ripple":
            target.update(ripple_mv=.001)
        circuit = dict(base,nodes=[n for n in base["nodes"] if n!="vout"]) if prompt=="no_output" else base
        body = post("agent/pi/stream",dict(**config,prompt=prompt,target=target,circuit=circuit,
            request_id=prompt,resume_value={"resume":.44,"bad_resume":.8}.get(prompt)))
        events=[json.loads(line[5:]) for line in body.splitlines() if line.startswith("data:")]
        end=events[-1]
        assert live()==original and not any(e["type"]=="text_delta" for e in events)
        if prompt in ("lie","budget","bad_resume","ripple","no_output"):
            assert end["type"]=="error" and not any(e.get("proposal") for e in events),events
            if prompt=="budget":
                assert sum(e["type"]=="turn_start" for e in events)==6
        else:
            assert end["verification"]["passed"] and end["turns"]==(0 if prompt in ("initial","resume") else 2),events
            if prompt=="initial":
                assert not end["proposal"]
            else:
                assert end["proposal"]["changed"]==["parameters"]
                if prompt=="interpolate":
                    assert any(e.get("local") for e in events)
                    assert .416 < end["verification"]["value"] < .44
                else:
                    assert end["proposal"]["circuit"]["parameters"]==dict(base["parameters"],D=.44)
            if prompt=="fix":
                first=next(e for e in events if e["type"]=="tool_execution_end")
                assert first["execution_ok"] and not first["ok"]
        print("PASS",prompt,flush=True)

    for prompt in ("v2cot_repair","v2cot_unresolved","v2cot_nested","v2cot_fresh"):
        body=post("agent/pi/stream",dict(**config,prompt=prompt,circuit=base,request_id=prompt))
        events=[json.loads(line[5:]) for line in body.splitlines() if line.startswith("data:")]
        steps=[e for e in events if e["type"]=="tool_execution_end"]
        if prompt!="v2cot_nested":
            assert steps[0]["ok"] and steps[0]["converged"] is None,steps
            assert not steps[1]["ok"] and steps[1]["converged"] is False,steps
            assert steps[2]["converged"] is None,steps
        end=events[-1]
        if prompt=="v2cot_unresolved":
            assert end["type"]=="error" and "POP" in end["message"] and not end.get("proposal"),end
        elif prompt=="v2cot_fresh":
            # The failed POP belonged to the previous document.
            assert steps[2]["ok"] and end["type"]=="agent_end",steps
            assert end["proposal"]["new_document"] and end["proposal"]["valid"],end
            assert end["proposal"]["circuit"]["meta"]["name"]=="divider",end
        else:
            assert steps[-1]["converged"] and end["type"]=="agent_end",steps
            assert end["proposal"]["new_document"] and end["proposal"]["valid"]
            assert end["proposal"]["circuit"]["parameters"]["Vref"]==4.99
        assert live()==original
        print("PASS",prompt,flush=True)

    def isolated(name):
        snapshot = dict(base, meta=dict(base["meta"], name=name))
        body = post("agent/pi/stream", dict(**config, prompt="filter", circuit=snapshot,
                    request_id=name, max_turns=2))
        end = [json.loads(line[5:]) for line in body.splitlines() if line.startswith("data:")][-1]
        assert end["request_id"] == name and end["proposal"]["circuit"]["meta"]["name"] == name
    with ThreadPoolExecutor(max_workers=2) as pool:
        list(pool.map(isolated, ["tab-A", "tab-B"]))
    assert live() == original
    print("PASS parallel editors", flush=True)


def benchmark(url, token):
    """Opt-in. Sends only the bundled Buck fixture to the configured provider."""
    base = json.loads(Path("examples/m1_buck_12v5v_ccm.circuit.json").read_text("utf8"))
    results = []
    for lo,hi in [(5,5.15),(4.45,4.48),(5.495,5.505)]:
        target = dict(param="D",lower=.3,upper=.6,v_min=lo,v_max=hi,ripple_mv=5)
        payload = dict(circuit=base, prompt="按所设范围调整参数",target=target,
                       request_id=f"buck-{lo}",max_turns=4,ptc_mode=False)
        req = urllib.request.Request(url+"/api/agent/pi/stream", json.dumps(payload).encode(),
            {"Authorization":"Bearer "+token, "Content-Type":"application/json"})
        start = time.monotonic()
        row = dict(volts=[lo,hi],passed=False,turns=0,measurements=[])
        try:
            with urllib.request.urlopen(req, timeout=120) as response:
                for line in response:
                    if not line.startswith(b"data:"):
                        continue
                    e=json.loads(line[5:])
                    if e["type"]=="turn_start":
                        row["turns"]=e["turn"]
                    elif e["type"]=="measurement":
                        m=e["report"]
                        if e.get("local"):
                            row["local_interpolation"]=True
                        row["measurements"].append([m["value"],m["vout"],m["ripple_mv"]])
                    elif e["type"]=="error":
                        row["failure"]="unverified" if "未达到" in e["message"] else "execution"
                    elif e["type"]=="agent_end":
                        m=e["verification"]
                        proposal=e["proposal"]
                        row["passed"]=bool(m and proposal and m["passed"] and lo<=m["vout"]<=hi
                            and 0<=m["ripple_mv"]<=5 and .3<=m["value"]<=.6
                            and proposal["changed"]==["parameters"]
                            and proposal["circuit"]["parameters"]==dict(base["parameters"],D=m["value"]))
        except (OSError, ValueError, KeyError, TypeError) as error:
            row["failure"]=type(error).__name__
        row["seconds"]=round(time.monotonic()-start,2)
        results.append(row)
        print(json.dumps(row),flush=True)
    print(json.dumps(dict(first=sum(r["passed"] and r["turns"]==1 for r in results),
                          within_budget=sum(r["passed"] for r in results),total=len(results))))
    if not all(r["passed"] for r in results):
        raise SystemExit(1)


if __name__ == "__main__":
    with tempfile.TemporaryDirectory() as tmp, ThreadingHTTPServer(("127.0.0.1",0),LocalModel) as model:
        Thread(target=model.serve_forever, daemon=True).start()
        config = dict(base_url=f"http://127.0.0.1:{model.server_port}/v1", model="mock-local",api_key="sk-mock")
        cfg = Path(tmp)/"config.json"
        cfg.write_text(json.dumps(config), encoding="utf8")
        token = secrets.token_hex(24)
        with socket.socket() as sock:
            sock.bind(("127.0.0.1",0))
            port = sock.getsockname()[1]
        env = dict(os.environ, VELOPWL_PROJECTS_PATH=tmp+"/projects.json", VELOPWL_AGENT_CONFIG=str(cfg),
                   VELOPWL_API_TOKEN=token, VELOPWL_API_TOKEN_PATH=tmp+"/session")
        exe = "target/release/velopwl-server" + (".exe" if os.name == "nt" else "")
        bench = "--benchmark-configured" in sys.argv
        real = bench or "--serve-configured" in sys.argv
        if real:
            env.pop("VELOPWL_AGENT_CONFIG")
        proc = subprocess.Popen([exe,"--port",str(port),"--static-dir","web/dist"],env=env,
                                creationflags=getattr(subprocess,"CREATE_NO_WINDOW",0))
        try:
            url = f"http://127.0.0.1:{port}"
            for _ in range(100):
                try:
                    with socket.create_connection(("127.0.0.1",port),timeout=.2):
                        break
                except OSError:
                    time.sleep(.1)
            if not real:
                exercise(url, token, config)
            if bench:
                benchmark(url,token)
            elif real or "--serve" in sys.argv:
                model.retried = False
                print(url, flush=True)
                input("Press Enter to stop the isolated fixture.")
        finally:
            proc.terminate()
            proc.wait()
            model.shutdown()
