"""Run against an isolated server started with VELOPWL_PROJECTS_PATH set to a fresh file."""
import os
if not os.environ.get("VELOPWL_PROJECTS_PATH") or os.path.exists(os.environ["VELOPWL_PROJECTS_PATH"]):
    raise SystemExit("Use a fresh VELOPWL_PROJECTS_PATH for the test server and client.")
from pathlib import Path
from playwright.sync_api import sync_playwright, expect
import sys

url, output = sys.argv[1:3]
out = Path(output)
out.mkdir(exist_ok=True, parents=True)
with sync_playwright() as pw:
    browser = pw.chromium.launch(channel="chrome")
    page = browser.new_page(viewport={"width":1440,"height":900})
    page.set_default_timeout(12000)
    errors = []
    page.on("pageerror", lambda e: errors.append(str(e)))
    page.on("response", lambda r: errors.append((r.status, r.url)) if r.status >= 400 else None)
    page.goto(url,wait_until="domcontentloaded")
    page.locator(".react-flow__node").first.wait_for()
    def shot(name):
        page.wait_for_timeout(480)
        page.screenshot(path=out/(name+".png"))
    def btn(name):
        return page.get_by_role("button",name=name,exact=True)
    def tool(title):
        return page.locator('button[title^="'+title+'"]').first
    def example(text):
        arrow = page.locator(".doc-pill svg").last.bounding_box()
        page.mouse.click(arrow["x"]+arrow["width"]/2, arrow["y"]+arrow["height"]/2)
        expect(page.locator(".doc-pill")).to_have_attribute("aria-expanded","true")
        folder=page.locator(".doc-folder-toggle")
        if folder.get_attribute("aria-expanded")=="false":
            folder.click()
        items=page.locator(".doc-folder-items button")
        assert items.count()>=10
        items.filter(has_text=text).first.click()
        page.wait_for_timeout(750)
    def node(name):
        return page.locator('.react-flow__node[data-id="'+name+'"]')
    def transform(name):
        return node(name).evaluate("e=>e.style.transform")
    def drag(locator,dx,dy):
        box=locator.bounding_box()
        x,y=box['x']+box['width']/2,box['y']+box['height']*.35
        page.mouse.move(x,y)
        page.mouse.down()
        page.mouse.move(x+dx,y+dy,steps=12)
        page.mouse.up()
        page.wait_for_timeout(350)
    shot("light")
    for theme in ("light","dark"):
        page.emulate_media(color_scheme=theme)
        page.wait_for_timeout(350)
        contrast = page.evaluate("""() => {
          const c=document.createElement('canvas').getContext('2d',{willReadFrequently:true});
          function luminance(color) {
            c.fillStyle=color; c.fillRect(0,0,1,1);
            const rgb=Array.from(c.getImageData(0,0,1,1).data).slice(0,3).map(v=>v/255)
              .map(v=>v<=0.04045?v/12.92:((v+0.055)/1.055)**2.4);
            return rgb[0]*0.2126+rgb[1]*0.7152+rgb[2]*0.0722;
          }
          const style=getComputedStyle(document.documentElement);
          const get=name=>luminance(style.getPropertyValue('--'+name).trim());
          return ['ink','muted','accent','ch1','ch2','ch3','ch4'].flatMap(fg=>['panel','surface-2','bg'].map(bg=>{
            const [a,b]=[get(fg),get(bg)].sort((x,y)=>y-x);return (a+.05)/(b+.05);
          }))
        }""")
        print(theme, "minimum text token contrast", min(contrast))
        assert min(contrast)>=4.5
    page.emulate_media(color_scheme="light")
    example("闭环")
    import json
    def press(key):
        page.keyboard.press(key)
        page.wait_for_timeout(260)
    def selected(*ids):
        expect(page.locator(".react-flow__node.selected")).to_have_count(len(ids))
        for ident in ids:
            assert node(ident).evaluate("el => el.classList.contains('selected')")
    def snapshot():
        tool("更多工具").click()
        with page.expect_download() as download:
            page.get_by_text("下载原理图",exact=False).first.click()
        return json.loads(download.value.path().read_text(encoding="utf8"))
    def by_id(data, ident):
        return next(e for e in data["elements"] if e["id"] == ident)
    press("g")
    expect(tool("切换至 16 px")).to_have_text("8px")
    press("g")
    node("R1").click()
    press("p")
    press("Delete")
    expect(node("R1")).to_be_visible()
    press("v")
    node("R1").click()
    for _ in range(2):
        press("r")
        selected("R1")
        expect(page.locator(".cad-toolbar")).to_contain_text("已选 1")
    assert snapshot()["layout"]["R1"]["rot"] == 180
    press("Control+z")
    press("Control+z")
    node("R1").click()
    initial = transform("R1")
    press("ArrowRight")
    moved = transform("R1")
    assert moved != initial and tool("撤销").is_enabled()
    press("Control+z")
    assert transform("R1") == initial
    press("Control+y")
    assert transform("R1") == moved
    press("Control+c")
    press("Control+v")
    selected("R2")
    press("Control+v")
    selected("R3")
    assert transform("R2") != transform("R3")
    boxes = [node(k).bounding_box() for k in ("R1","R2","R3")]
    assert all(b["x"] >= a["x"] + a["width"] for a,b in zip(boxes,boxes[1:]))
    press("Delete")
    assert node("R3").count()==0 and node("R2").count()==1 and node("R1").count()==1
    press("Control+z")
    node("R3").wait_for()
    node("C1").click()
    node("R1").click(modifiers=["Shift"])
    selected("C1","R1")
    press("r")
    selected("C1","R1")
    press("Control+z")
    press("Escape")
    selected()
    print("Repeat rotation, selection, paste, delete, keyboard movement and history OK")
    node("R1").click()
    label = page.get_by_label("元件标识 Label")
    label.fill("C1")
    label.press("Enter")
    expect(label).to_have_value("R1")
    expect(page.locator(".toast-err")).to_contain_text("元件标识不可用")
    page.locator(".toast-err button").click()
    label.fill("RTEST")
    label.press("Enter")
    node("RTEST").wait_for()
    assert transform("RTEST")==moved
    data=snapshot()
    assert "R1" not in data["layout"] and "RTEST" in data["layout"]
    print("Rename kept coordinates")
    page.locator(".doc-pill").click()
    with page.expect_response(lambda r:r.url.endswith("/api/projects") and r.request.method=="POST") as response:
        tool("保存当前原理图").click()
    saved=response.value.json()["project"]
    assert saved["circuit"]["layout"]["RTEST"]==data["layout"]["RTEST"]
    expect(page.locator(".doc-pill")).to_have_attribute("aria-expanded","false")
    example("COT")
    page.locator(".doc-pill").click()
    page.locator(".doc-list .doc-row-main").filter(has_text=saved["name"]).first.click()
    node("RTEST").wait_for()
    assert transform("RTEST")==moved
    print("Project save, switch, reopen OK")
    shot("project-reopened")
    page.locator(".palette-item").first.click()
    page.wait_for_timeout(420)
    new_id=page.locator(".react-flow__node.selected").first.get_attribute("data-id")
    print("Palette addition",new_id)
    assert new_id and new_id not in [e["id"] for e in data["elements"]]
    def pin(ident,field):
        return node(ident).locator('[data-handleid="pin:'+field+'"]').first
    def join(a,b):
        x,y=a.bounding_box(),b.bounding_box()
        page.mouse.move(x["x"]+x["width"]/2,x["y"]+x["height"]/2)
        page.mouse.down()
        page.mouse.move(y["x"]+y["width"]/2,y["y"]+y["height"]/2,steps=22)
        page.mouse.up()
        page.wait_for_timeout(450)
    join(pin("RTEST","p"),pin(new_id,"p"))
    after=snapshot()
    print("Physical connection",by_id(after,new_id))
    assert by_id(after,new_id)["p"]=="vout"
    assert not any(k.endswith("-tgt") for e in after["elements"] for k in e)
    press("Control+z")
    assert by_id(snapshot(),new_id)["p"]!="vout"
    print("Wire drag to new component, saved pin data and undo OK")
    gate = page.locator('.react-flow__edge[data-id*="gate-CMP-S1"] .react-flow__edge-path').first
    point = gate.evaluate("""p => {
        const pt=p.getPointAtLength(p.getTotalLength()*.4).matrixTransform(p.getScreenCTM());
        return [pt.x,pt.y];
    }""")
    page.mouse.click(*point)
    btn("断开").click()
    detached = by_id(snapshot(),"S1")["control"]
    assert detached["type"]=="signal" and detached["signal"]!="gate"
    press("Control+z")
    assert by_id(snapshot(),"S1")["control"]["signal"]=="gate"
    print("Disconnect and undo preserve signal-driven switch mode")
    # Start at the symbol itself, not the invisible center of a React Flow handle.
    btn("探针模式").click()
    page.locator(".palette-item").nth(1).drag_to(page.locator(".react-flow__pane"), target_position={"x":350,"y":200})
    page.wait_for_timeout(650)
    cap=page.locator(".react-flow__node.selected").first.get_attribute("data-id")
    assert cap and cap.startswith("C") and cap!="C1"
    assert "active" in btn("选择模式").get_attribute("class")
    def tip(ident,side):
        r=node(ident).locator(".snode-svg-wrap svg").first.bounding_box()
        return (r["x"]+(1 if side=="left" else r["width"]-1), r["y"]+r["height"]/2)
    def check_join():
        after=snapshot()
        net=by_id(after,cap)["p"]
        assert net==by_id(after,new_id)["n"]
        assert page.locator(".react-flow__edge").evaluate_all(
            "(edges, ids) => edges.some(e => ids.every(id => e.dataset.id.includes(id)))", [cap,new_id])
    page.mouse.move(*tip(cap,"left"))
    page.mouse.down()
    page.mouse.move(*tip(new_id,"right"),steps=22)
    expect(page.locator(".react-flow__connection")).to_have_count(1)
    page.mouse.up()
    page.wait_for_timeout(350)
    check_join()
    shot("new-wire")
    press("Control+z")
    undone=snapshot()
    assert by_id(undone,cap)["p"]!=by_id(undone,new_id)["n"]
    node(cap).click()
    press("r")
    r=node(cap).locator(".snode-svg-wrap svg").first.bounding_box()
    page.mouse.click(r["x"]+r["width"]/2,r["y"]+1)
    page.mouse.click(*tip(new_id,"right"))
    page.wait_for_timeout(350)
    check_join()
    print("Placed from probe mode, dragged from SVG lead, undid and click-wired rotated component")
    with page.expect_response(lambda r:r.url.endswith("/api/projects") and r.request.method=="POST") as response:
        press("Control+s")
    assert response.value.json()["project"]["id"] == saved["id"]
    expect(page.locator(".doc-dot.dirty")).to_have_count(0)
    node(cap).click()
    press("ArrowRight")
    pos=transform(cap)
    expect(page.locator(".doc-dot.dirty")).to_be_visible()
    page.on("dialog",lambda d:d.accept())
    page.reload()
    node(cap).wait_for()
    assert transform(cap)==pos
    expect(page.locator(".doc-dot.dirty")).to_be_visible()
    print("Ctrl+S, dirty state and draft recovery OK")
    assert not errors,errors
    browser.close()
