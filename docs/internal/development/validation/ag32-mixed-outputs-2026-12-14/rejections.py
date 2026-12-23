"""Exercise the packaged CLI with assignments outside the package I/O profile."""
import json
from pathlib import Path
import subprocess
import sys
import tempfile

root = Path(__file__).resolve().parent
engine = Path(sys.argv[1]).resolve()
for package, first in (("L64", 33), ("L100", 51)):
    control = root / "source" / f"{package}-wire-0"
    single = (control / "top.v").read_text()
    binding = f"set_io q PIN_{first}\n"
    pair = binding + f"set_io r PIN_{first + 1}\n"
    for name, rtl, pcf in [
        ("input-clock", "module top(input wire q, output reg r); always @(posedge q) r <= ~r; endmodule", pair),
        ("unbound-readback", """module top(inout wire q, output wire r);
            wire a; (* keep *) MCU_DIN mcu_haddr2(.DIN(a));
            assign q = a ? 1'b0 : 1'bz; assign r = ~q; endmodule""", binding),
        ("unmapped-tristate", """module top(output wire q);
            wire a; (* keep *) MCU_DIN mcu_haddr2(.DIN(a));
            assign q = a ? 1'b0 : 1'bz; endmodule""", f"set_io q PIN_{first-1}\n"),
        ("duplicate", "module top(output wire q, output wire r); assign q=0; assign r=1; endmodule",
         binding + f"set_io r PIN_{first}\n"),
        ("outside", single, f"set_io q PIN_101\n"),
        ("gap", single, f"set_io q PIN_{first - 1}\n"),
        ("unassigned", single, ""),
        ("wrong-port", single, binding.replace(" q ", " missing ")),
    ]:
        with tempfile.TemporaryDirectory() as temp:
            d = Path(temp)
            req = json.loads((control / "request.json").read_text())
            req["directory"] = temp
            (d / "top.v").write_text(rtl + "\n")
            (d / "board.pcf").write_text(pcf)
            (d / "request.json").write_text(json.dumps(req))
            result = subprocess.run([engine, "build", d / "request.json"], timeout=120,
                                    capture_output=True, text=True)
            assert result.returncode and not (d / "fabric.bin").exists(), (package, name)
            error = next(line for line in result.stderr.splitlines() if line.startswith("Error:"))
            print(package, name, error.replace(temp, "."), flush=True)
