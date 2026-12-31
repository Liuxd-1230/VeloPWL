"""Run with python scripts/browser_qa.py http://127.0.0.1:3001 output_dir against a test server."""
from pathlib import Path
from playwright.sync_api import sync_playwright, expect
import json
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
        page.locator(".doc-pill").click()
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
    # Compare rendered SVG endpoints in screen space with the actual junction,
    # independently of the layout model and its grid constants.
    def check_output_corner():
        errors_px = page.evaluate("""() => {
          const center = selector => {
            const r = document.querySelector(selector).getBoundingClientRect();
            return {x:r.x+r.width/2, y:r.y+r.height/2};
          };
          const dot = center('[data-id="__junc_vout_1"] .junc-dot');
          const pin = center('[data-id="R1"] .shandle');
          const body = center('[data-id="R1"] svg');
          const delta = (id,end) => {
            const path = document.querySelector('[data-id="'+id+'"] .react-flow__edge-path');
            const pt = path.getPointAtLength(end ? path.getTotalLength() : 0)
              .matrixTransform(path.getScreenCTM());
            return Math.hypot(pt.x-dot.x,pt.y-dot.y);
          };
          return [delta("net-vout-bus-__junc_vout_0-__junc_vout_1",true),
                  delta("net-vout-__junc_vout_1-R1",false),
                  Math.abs(dot.x-pin.x),Math.abs(pin.x-body.x)];
        }""")
        assert max(errors_px)<0.5, errors_px
    shot("light")
    drag(node("R1"),-70,52)
    check_output_corner()
    page.keyboard.press("Control+z")
    page.wait_for_timeout(450)
    print("Output rail, junction, drop and R1 aligned within half a screen pixel")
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
          return ['ink','muted','accent'].flatMap(fg=>['panel','surface-2','bg'].map(bg=>{
            const [a,b]=[get(fg),get(bg)].sort((x,y)=>y-x);return (a+.05)/(b+.05);
          }))
        }""")
        print(theme, "minimum text token contrast", min(contrast))
        assert min(contrast)>=4.5
    page.emulate_media(color_scheme="light")
    example("闭环")
    tap = "__junc_vout_tap"
    original, reference = transform("C1"), transform(tap)
    zoom = page.locator(".react-flow__viewport").evaluate(
        "el => new DOMMatrix(getComputedStyle(el).transform).a")
    drag(node("C1"), 216 * zoom, -128 * zoom)
    assert transform("C1") != original and transform(tap) == reference
    shot("c1-crossing")
    page.keyboard.press("Control+z")
    page.wait_for_timeout(350)
    assert transform("C1") == original and transform(tap) == reference
    print("C1 crossing and feedback tap OK")
    before=transform("R1")
    drag(node("R1"),32,42)
    moved=transform("R1")
    assert moved!=before and tool("撤销").is_enabled()
    for key,position in [("z",before),("y",moved),("z",before)]:
        page.keyboard.press("Control+"+key)
        page.wait_for_timeout(350)
        assert transform("R1")==position
    print("Drag, undo, redo OK")
    path=page.locator('.react-flow__edge[data-id*="gate-CMP-S1"] .react-flow__edge-path').first
    start=path.get_attribute("d")
    point=path.evaluate("""p=>{
      const pt=p.getPointAtLength(p.getTotalLength()*.4).matrixTransform(p.getScreenCTM());
      return [pt.x,pt.y]
    }""")
    page.mouse.click(*point)
    handle=page.locator(".wire-waypoint-handle").first
    expect(handle).to_be_visible()
    drag(handle,20,20)
    adjusted=path.get_attribute("d")
    assert adjusted!=start
    for key,expected in [("z",start),("y",adjusted)]:
        page.keyboard.press("Control+"+key)
        expect(path).to_have_attribute("d",expected)
    handle.dblclick()
    expect(path).to_have_attribute("d",start)
    for key,expected in [("z",adjusted),("y",start)]:
        page.keyboard.press("Control+"+key)
        expect(path).to_have_attribute("d",expected)
    page.set_viewport_size({"width":800,"height":700})
    shot("wire-tools")
    bar=page.locator(".edge-action-bar")
    assert bar.bounding_box()["height"] <= 48
    assert not page.locator(".cad-toolbar").count()
    page.keyboard.press("Escape")
    expect(bar).to_have_count(0)
    page.set_viewport_size({"width":1440,"height":900})
    print("Wire control and history OK")
    page.emulate_media(color_scheme="dark")
    tool("运行").click()
    page.get_by_text("波特图",exact=True).first.click()
    for value,expectation in [("zout","峰值输出阻抗"),("gvg","峰值输入增益")]:
        page.locator(".dock-head select").first.select_option(value)
        page.get_by_text("扫频",exact=True).first.click()
        expect(page.locator(".metrics-strip")).to_contain_text(expectation)
        expect(page.locator(".metrics-strip")).not_to_contain_text("裕度")
        shot(value)
    page.get_by_text("环路套件",exact=True).first.click()
    node("BP1").wait_for()
    shot("kit")
    assert node("VAC1").count()==1
    assert page.locator('.react-flow__edge[data-id*="vfb_inj"]').count()>=2
    for width,height in [(800,700),(1280,800)]:
        page.set_viewport_size({"width":width,"height":height})
        shot("dark-"+str(width))
        assert page.locator(".canvas-wrap").evaluate("""el=>{
          const box=el.getBoundingClientRect();
          return [...el.querySelectorAll('.react-flow__node')].every(n=>{
            const b=n.getBoundingClientRect();return b.left>=box.left-1&&b.right<=box.right+1&&b.top>=box.top-1&&b.bottom<=box.bottom+1;
          })
        }"""),width
    print("AC modes, injection, fit OK")
    page.emulate_media(color_scheme="light",reduced_motion="reduce")
    page.set_viewport_size({"width":1440,"height":900})
    page.once("dialog",lambda d:d.dismiss())
    example("COT")
    assert node("BP1").count()==1
    page.once("dialog",lambda d:d.accept())
    example("COT")
    node("SR_COT").wait_for()
    tool("更多工具").click()
    btn("扫描 / 蒙特卡洛").click()
    btn("蒙特卡洛").click()
    page.get_by_label("样本数 (N)").select_option("16")
    page.get_by_label("Vout 规格下限").fill("10")
    page.locator(".mc-tol-item").filter(has_text="C1 · ESR").locator("input[type=checkbox]").check()
    shot("tolerance")
    btn("运行蒙特卡洛").click()
    page.locator(".mc-failures").wait_for(timeout=90000)
    assert page.locator(".mc-failures li").count()==16
    shot("diagnostics")
    page.keyboard.press("Escape")
    print("Unsaved changes, COT, ESR, N=16 and failure diagnostics OK")
    tool("更多工具").click()
    btn("导入 SPICE / 器件").click()
    page.locator("dialog[open] textarea").fill("V1 vin 0 DC {Undefined}\nR1 vin 0 1k\n.end")
    btn("执行解析 / 拟合").click()
    expect(page.locator(".import-result")).to_contain_text("IMP-E002")
    shot("import")
    page.keyboard.press("Escape")
    expect(page.locator(".metrics-strip")).to_have_count(0)
    print("Invalid deck rejected", errors)
    page.once("dialog", lambda d: d.accept())
    example("Buck 12V→5V CCM")
    if not page.locator(".palette-item").count():
        btn("元件库").click()
    page.locator(".palette-item").first.click()
    node("R2").wait_for()
    for i,net in enumerate(("vout","sw")):
        field=page.locator("[list=velopwl-net-suggestions]").nth(i)
        field.fill(net)
        field.press("Enter")
        expect(field).to_have_value(net)
    def export_elements():
        tool("更多工具").click()
        with page.expect_download() as dl:
            page.get_by_text("下载原理图",exact=False).first.click()
        return json.loads(dl.value.path().read_text(encoding="utf8"))["elements"]
    before=export_elements()
    assert next(e for e in before if e["id"]=="R2")["p"]=="vout"
    btn("重排").click()
    shot("parallel-reflow")
    assert before==export_elements()
    for net,side in (("sw","left"),("vout","right")):
        path=page.locator(f'.react-flow__edge[data-id="net-{net}-branch-L1-R2"] .react-flow__edge-path')
        expect(path).to_have_count(1)
        assert path.get_attribute("d").count("L")==2
        pin="n" if side=="left" else "p"
        expect(node("R2").locator(f'[data-handleid="pin:{pin}"]')).to_have_attribute("data-handlepos",side)
    print("Parallel branch reflow preserves pin data with one bend per side")
    assert not errors
    browser.close()
