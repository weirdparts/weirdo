"""Re-encode the saved Rust routes with AGaMEMnon on PYTHONPATH."""
import gzip
import json
import tempfile
from pathlib import Path

from agamemnon.engine import bitgen, lzw_codec, special_routes

root = Path(__file__).resolve().parent
with tempfile.TemporaryDirectory() as scratch:
    scratch = Path(scratch)
    graph = special_routes.emit_source_fresh_physical_devdb(scratch / "devdb")
    for case in sorted((root / "source").iterdir()):
        # The Rust port renamed the AGaMEMnon checkpoint attributes and environment.
        text = gzip.decompress((case / "top_routed.json.gz").read_bytes()).decode()
        routed = scratch / "routed.json"
        routed.write_text(text.replace('"AGRV2K_', '"AGAMEMNON_'))
        env = {k.replace("AGRV2K_", "AGAMEMNON_", 1): v
               for k, v in json.loads((case / "environment.json").read_text()).items()}
        env.update(AGAMEMNON_DATA=str(bitgen.CHIPDB_ROOT), AGAMEMNON_SPECIAL_ROUTE_DEVDB=str(graph))
        out = scratch / "fabric.bin"
        bitgen.build(str(routed), str(out), env)
        packed = out.read_bytes()
        assert packed == (case / "reference.bin").read_bytes(), case
        assert packed[:8] + bytes(lzw_codec.decode(packed[8:])) == gzip.decompress(
            (case / "fabric.bin.gz").read_bytes()), case
    for case in (root / "supra").iterdir():
        packed = (case / "top.bin").read_bytes()
        assert packed[:8] + bytes(lzw_codec.decode(packed[8:])) == gzip.decompress(
            (case / "image.bin.gz").read_bytes()), case
print("All source images match the independently rebuilt reference byte for byte.")
