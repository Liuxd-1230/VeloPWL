"""Compare SIMetrix Netlist /simplis /nodemap output against exported instance pin records."""
from pathlib import Path
import re
import sys

root = Path(sys.argv[1])
files = sorted(root.glob("*.sxnet"))
if not files:
    raise SystemExit("No native .sxnet files found")
for path in files:
    deck = path.read_text(encoding="utf8")
    schematic = path.with_suffix(".sxsch").read_text(encoding="utf8")
    names = {"0":"0"}
    for name, number in re.findall(r"(?mi)^\.node_map\s+(\S+)\s+(\d+)", deck):
        assert number not in names, (path.name, name, number, names[number])
        names[number] = name.upper()
    devices = {}
    for line in deck.splitlines():
        fields = line.split()
        if not fields or fields[0].startswith((".", "*")):
            continue
        ref = fields[0].split("$")[-1].upper()
        assert ref not in devices, (path.name, ref)
        devices[ref] = fields[1:]
    count=0
    for block in re.findall(r"(?s)\.Instance\n(.*?)\.EndInstance", schematic):
        ref = re.search(r'Property name="REF" value="([^"]+)"', block)
        if not ref:
            continue
        ref = ref[1].upper()
        expected = re.findall(r'pin\d+="([^"]+)"', block)
        expected = [n.lstrip("#").upper() for n in expected]
        actual = [names.get(n,n) for n in devices.pop(ref)[:len(expected)]]
        assert expected and expected == actual, (path.name,ref,expected,actual)
        count+=len(expected)
    assert count and not devices, (path.name, devices)
    print(path.stem, count, "native pin connections verified")
