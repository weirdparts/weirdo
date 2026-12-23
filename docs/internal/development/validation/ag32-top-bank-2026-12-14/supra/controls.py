"""Write the Supra control inputs to a new directory. Run with Python 3.9+."""
import json
import sys
from pathlib import Path

here = Path(__file__).resolve().parent
prior = here.parents[1] / "ag32-large-top-outputs-2026-12-14/supra"
out = Path(sys.argv[1])
out.mkdir()
for name in json.loads((here / "routes.json").read_text()):
    if name.startswith("independent-"):
        # The existing L64-match-pair control supplies these two paths.
        continue
    width = 4 if name.startswith("4-") else 24
    pkg, *pins = name.removeprefix("4-").split("-")
    ports = ["PIN_" + pin for pin in pins]
    rtl = (prior / f"{pkg}-idle/top.v").read_text()
    rtl = rtl.replace("  PIN_HSE\n);", "  PIN_HSE, " + ", ".join(ports) + "\n);", 1)
    rtl = rtl.replace("input PIN_HSE;", "input PIN_HSE;\n" + "\n".join(f"output {p};" for p in ports), 1)
    probe = f"reg [{width - 1}:0] probe = 0;\nalways @(posedge sys_gck) probe <= probe + 1'b1;\n"
    probe += "\n".join(f"assign {p} = probe[{3 if width == 4 else i}];" for i, p in enumerate(ports))
    rtl = rtl.replace("ahb_slave user_logic(", probe + "\nahb_slave user_logic(", 1)
    assert probe in rtl and f"PIN_HSE, {ports[0]}" in rtl
    case = out / name
    case.mkdir()
    (case / "top.v").write_text(rtl)
    (case / "pads.asf").write_text("".join(f"set_location_assignment {p} -to {p}\n" for p in ports))
    (case / "run.sh").write_text(f"""set -eu
af --setup --design top --top_module top --device AGRV2K{pkg} --verilog top.v >setup.log 2>&1
cat pads.asf >> top.asf
yosys -c af_map.tcl top.v >map.log 2>&1
af --batch --mode NATIVE --seed 666 -X 'set db_io_name_priority true' >batch.log 2>&1
grep 'Total 0 fatals, 0 errors,' batch.log
""")
