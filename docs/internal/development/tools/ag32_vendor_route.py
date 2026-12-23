#!/usr/bin/env python3
"""Read and rewrite the routing of an AGM Supra build, to use the vendor as an oracle.

    ag32_vendor_route.py show   <work dir> [design]
    ag32_vendor_route.py reload <work dir> <net> <node,node,...>

`show` decodes `alta_db/route.tx` and the bitstream of a finished Supra build and prints
every routed hop with the selector bits the vendor wrote for its destination mux. That is
ground truth for how a hop is encoded.

`reload` replaces one net's path in a copy of the work dir, reloads it with Supra's own
`FLOW=LOAD`, and prints the hops and selectors of what Supra produced. Supra keeps a path
it accepts and reroutes one it does not, so compare the printed path with the one given.
Node occupancy in the file has to agree with the paths or Supra discards the route; this
tool keeps it consistent.

Nothing from the vendor is stored here. The file codec's tables are read from your own
Supra `af` binary at run time.

Environment:
    AGAMEMNON_ROOT  AGaMEMnon checkout (for its codec, LZW and feature tables)
    AG32_SUPRA_AF   path to Supra's bin/af (to read the codec tables)
    AG32_SUPRA_RUN  for `reload`: a command run as `$AG32_SUPRA_RUN <work dir> <shell command>`
                    that executes the shell command inside the work dir with Supra on PATH
                    (Supra is x86-64 Linux; a container wrapper is the usual choice)

Node names are `X<x>Y<y>_<resource>`, for example `X17Y4_RMUX27`.
"""
import os
import re
import shutil
import subprocess
import sys

ROOT = os.environ.get("AGAMEMNON_ROOT")
if not ROOT:
    sys.exit("set AGAMEMNON_ROOT")
sys.path.insert(0, ROOT)
from agamemnon.engine import codec_validate as codec  # noqa: E402
from agamemnon.engine import default_frame, lzw_codec  # noqa: E402

NODE = re.compile(r'^\s+(\d+:\d+:#\d+) "(\w+)\((\d+),(\d+)\):(\w+?)(\d+)"')
# Selections per wire and wires per CFG group in logic tiles.
FIELD = {"RMUX": (10, 6), "IMUX": (12, 4)}
# Cost Supra writes for a node used once; any other value makes it discard the route.
USED_COST = "1.3125"


def banks():
    """The 100 substitution tables of the vendor's text-file codec, from the af binary."""
    path = os.environ.get("AG32_SUPRA_AF")
    if not path:
        sys.exit("set AG32_SUPRA_AF to Supra's bin/af")
    data = open(path, "rb").read()
    alphabet = set(codec.ALPHA)
    start = data.find(bytes(codec.ALPHA))
    if start < 0:
        sys.exit("codec alphabet not found in %s" % path)
    # The tables follow the alphabet, each a permutation of it, at a fixed stride.
    for offset in range(start + 96, start + 4096):
        for stride in (96, 104, 112, 128):
            if all(set(data[offset + stride * t:offset + stride * t + 96]) == alphabet
                   for t in range(codec.N)):
                perms = [data[offset + stride * t:offset + stride * t + 96] for t in range(codec.N)]
                dec = [bytearray(range(256)) for _ in range(codec.N)]
                enc = [bytearray(range(256)) for _ in range(codec.N)]
                for t, perm in enumerate(perms):
                    for j in range(96):
                        dec[t][codec.ALPHA[j]] = perm[j]
                        enc[t][perm[j]] = codec.ALPHA[j]
                return dec, enc
    sys.exit("codec tables not found in %s" % path)


def read_route(workdir, tables):
    raw = open(os.path.join(workdir, "alta_db", "route.tx"), "rb").read()
    return codec.decode(raw, tables).decode("latin1")


def name(match):
    return "X%sY%s_%s%s" % match.group(3, 4, 5, 6)


def nets(text):
    """{net: [node names in path order]} for single-segment nets, plus {name: line prefix}."""
    paths = {}
    ids = {}
    current = None
    mode = None
    for line in text.split("\n"):
        match = NODE.match(line)
        if match:
            ids[name(match)] = (match.group(1), "%s(%s,%s):%s%s" % match.group(2, 3, 4, 5, 6))
        header = re.match(r'^ net : #\d+ - "(.*)"', line)
        if header:
            current = header.group(1)
            paths[current] = []
            mode = None
            continue
        if line.startswith(("Skews", "Slices", "Nodes")):
            current = None
        section = re.match(r"^  (path|steiner|segment|reached) : ", line)
        if section:
            mode = section.group(1)
            continue
        if current is not None and mode == "path" and match:
            paths[current].append(name(match))
    return paths, ids


def selector(image, features, node):
    """(cfg group, selections set in the image) for a logic-tile RMUX or IMUX, else None."""
    match = re.match(r"X(\d+)Y(\d+)_([A-Za-z]+)(\d+)$", node)
    if match is None:
        return None
    x, y, family, index = int(match.group(1)), int(match.group(2)), match.group(3), int(match.group(4))
    if family not in FIELD:
        return None
    width, per_group = FIELD[family]
    cfg = "CFG_%s%d" % (family, index // per_group)
    base = width * (index % per_group)
    selections = []
    for selection in range(base, base + width):
        cell = features.get((x, y, "%s[%d]" % (cfg, selection)))
        if cell is None:
            return None  # pad tiles keep their selectors in another tile
        if image[cell[0]] & cell[1]:
            selections.append(selection)
    return cfg, selections


def show(workdir, design, tables):
    text = read_route(workdir, tables)
    paths, _ = nets(text)
    blob = open(os.path.join(workdir, design + ".bin"), "rb").read()
    image = bytes(lzw_codec.decode(blob[8:]))[:99936]
    _, features = default_frame._feature_map()
    for net, path in paths.items():
        for source, destination in zip(path, path[1:]):
            print("%-14s %s -> %s  %s" % (net[:14], source, destination,
                                          selector(image, features, destination)))
    return paths


def rewrite(text, net, nodes):
    paths, ids = nets(text)
    missing = [node for node in nodes if node not in ids]
    if missing:
        sys.exit("unknown nodes: %s" % missing)
    old = {ids[node][1] for node in paths[net]}
    new = {ids[node][1] for node in nodes}
    out = []
    lines = text.split("\n")
    index = 0
    while index < len(lines):
        line = lines[index]
        if re.match(r'^ net : #\d+ - "%s"' % re.escape(net), line):
            out.append(line)
            index += 1
            kept = {"steiner": [], "reached": []}
            mode = None
            while index < len(lines) and not lines[index].startswith((" net :", "Skews")):
                section = re.match(r"^  (path|steiner|segment|reached) : ", lines[index])
                if section:
                    mode = section.group(1)
                elif mode in kept:
                    kept[mode].append(lines[index])
                index += 1
            out.append("  path : %d" % len(nodes))
            out += ['   %s "%s"' % ids[node] for node in nodes]
            out.append("  steiner : %d" % len(kept["steiner"]))
            out += kept["steiner"]
            out += ["  segment : 1", "   %d" % len(nodes)]
            out.append("  reached : %d" % len(kept["reached"]))
            out += kept["reached"]
            continue
        state = re.match(r'^(\s+\d+:\d+:#\d+ "([^"]+)"\s+: \d+ - )\d+ \S+ (.*)$', line)
        if state and (state.group(2) in old or state.group(2) in new):
            line = state.group(1) + ("1 %s " % USED_COST if state.group(2) in new else "0 1 ") + state.group(3)
        out.append(line)
        index += 1
    return "\n".join(out)


def reload(workdir, net, nodes, tables):
    runner = os.environ.get("AG32_SUPRA_RUN")
    if not runner:
        sys.exit("set AG32_SUPRA_RUN")
    copy = workdir.rstrip("/") + ".reload"
    shutil.rmtree(copy, ignore_errors=True)
    shutil.copytree(workdir, copy)
    text = rewrite(read_route(copy, tables), net, nodes)
    with open(os.path.join(copy, "alta_db", "route.tx"), "wb") as stream:
        stream.write(codec.encode(text.encode("latin1"), tables))
    for stale in ("top.bin", "top_routed.v"):
        if os.path.exists(os.path.join(copy, stale)):
            os.remove(os.path.join(copy, stale))
    subprocess.run(runner.split() + [copy,
                   "af --batch --mode NATIVE --seed 666 -X 'set FLOW LOAD' >load.log 2>&1"],
                   check=False, timeout=900)
    if not os.path.exists(os.path.join(copy, "top.bin")):
        sys.exit("Supra produced no bitstream; see %s/load.log" % copy)
    paths = show(copy, "top", tables)
    print("kept the given path" if paths.get(net) == nodes else "REROUTED: the given path was not accepted")


def main():
    if len(sys.argv) < 3 or sys.argv[1] not in ("show", "reload"):
        sys.exit(__doc__)
    tables = banks()
    if sys.argv[1] == "show":
        show(sys.argv[2], sys.argv[3] if len(sys.argv) > 3 else "top", tables)
    else:
        if len(sys.argv) != 5:
            sys.exit(__doc__)
        reload(sys.argv[2], sys.argv[3], sys.argv[4].split(","), tables)


if __name__ == "__main__":
    main()
