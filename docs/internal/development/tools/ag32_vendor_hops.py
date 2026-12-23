#!/usr/bin/env python3
"""Collect the logic-fabric hops AGM Supra routes that the strict graph lacks, with their codewords.

    ag32_vendor_hops.py <out.csv> <Supra work dir>...

Reads every finished Supra build given (its `alta_db/route.tx` and `top.bin`), takes each
RMUX or OMUX -> RMUX or IMUX hop into a logic tile (not the x = 13 column) and the selector bits the vendor wrote for
its destination, and writes `pip,cfg_x,cfg_y,cfg,selections` rows for hops that are not in
the patched toolchain's strict graph. That is the format of
`agamemnon/engine/q32_vendor_hops.csv`. A hop is kept only if every build that used it wrote
the same codeword, no other source of the same destination has that codeword (in these
builds or in AGaMEMnon's clean table), it is not on the refused-pip list and it is not a
selector translation AGaMEMnon has withdrawn. It prints how
many hops AGaMEMnon already has a clean codeword for and whether the vendor agrees.

It then generalizes. In the logic tiles a hop's codeword depends only on its destination index, its
source and the source's offset, but long tracks are cut off near the array's edges and the x = 13
column, so near them one mux input selects a differently named track. Each (hop pattern, codeword)
seen at two or more tiles is therefore copied only to the other tiles inside the box those tiles
span, on the same side of x = 13, where the copy's source and destination exist, it is not refused
or withdrawn, and no other source of that destination has the codeword (counting the strict graph's
own hops). Copying a pattern beyond its box shorted nets onto the wrong track on silicon.

Build the strict graph once first (any Q32 build does) so `devdb_strict_pcf` exists.

Environment: as for ag32_vendor_route.py (AGAMEMNON_ROOT, AG32_SUPRA_AF).
"""
import collections
import csv
import os
import re
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ag32_vendor_route as V  # noqa: E402
from agamemnon.engine import default_frame, lzw_codec  # noqa: E402
from agamemnon.engine import routing_selectors  # noqa: E402

ENGINE = os.path.join(V.ROOT, "agamemnon", "engine")
WIRE = re.compile(r"X(\d+)Y(\d+)_([A-Za-z]+?)(\d+)$")
WIDTH = {"RMUX": 10, "IMUX": 12}
PER_GROUP = {"RMUX": 6, "IMUX": 4}
SOURCES = ("RMUX", "OMUX")


def parse(wire):
    match = WIRE.match(wire)
    return int(match.group(1)), int(match.group(2)), match.group(3), int(match.group(4))


def hops(text):
    """(source, destination) wire names for consecutive nodes of each path segment."""
    out = []
    path, lengths, mode = [], [], None

    def flush():
        start = 0
        for length in lengths or [len(path)]:
            segment = path[start:start + length]
            start += length
            out.extend(zip(segment, segment[1:]))

    for line in text.split("\n"):
        if re.match(r'^ net : #\d+ - "', line) or line.startswith(("Skews", "Slices", "Nodes")):
            flush()
            path, lengths, mode = [], [], None
            continue
        section = re.match(r"^  (path|steiner|segment|reached) : ", line)
        if section:
            mode = section.group(1)
            continue
        match = V.NODE.match(line)
        if mode == "path" and match:
            path.append(V.name(match))
        elif mode == "segment" and line.strip().isdigit():
            lengths.append(int(line.strip()))
    flush()
    return out


def logic(x, y):
    return 1 <= x <= 20 and x != 13 and 1 <= y <= 12


def local(destination, selections):
    _x, _y, family, index = parse(destination)
    block = WIDTH[family] * (index % PER_GROUP[family])
    return tuple(selection - block for selection in selections)


def main():
    if len(sys.argv) < 3:
        sys.exit(__doc__)
    tables = V.banks()
    _, features = default_frame._feature_map()
    graph = os.path.join(ENGINE, "uarch", "agrv2k", "devdb_strict_pcf", "dev_pips.csv")
    strict = {row["name"] for row in csv.DictReader(open(graph))}
    injected = os.path.join(ENGINE, "q32_vendor_hops.csv")
    if os.path.exists(injected):
        strict -= {row["pip"] for row in csv.DictReader(open(injected))}
    clean = routing_selectors.load_clean_edges(str(default_frame.CHIPDB_ROOT))
    wires = {row["name"] for row in csv.DictReader(open(os.path.join(os.path.dirname(graph), "dev_wires.csv")))}
    seen = collections.defaultdict(set)
    boxes = collections.defaultdict(set)
    pattern_codes = collections.defaultdict(set)
    agreement = collections.Counter()
    for workdir in sys.argv[2:]:
        text = V.read_route(workdir, tables)
        blob = open(os.path.join(workdir, "top.bin"), "rb").read()
        image = bytes(lzw_codec.decode(blob[8:]))[:99936]
        for source, destination in hops(text):
            if not (WIRE.match(source) and WIRE.match(destination)):
                continue
            sx, sy, sf, si = parse(source)
            dx, dy, df, di = parse(destination)
            # x = 13 is the BRAM and processor column, whose selectors bitgen
            # encodes from its own tables.
            if sf not in SOURCES or df not in WIDTH or dx == 13:
                continue
            found = V.selector(image, features, destination)
            if found is None or not found[1]:
                continue
            cfg, selections = found
            known = clean.get((dx, dy, df, di, sf, sx, sy, si))
            if known is not None:
                agreement["agree" if tuple(known) == local(destination, selections) else "DISAGREE"] += 1
            pattern = (df, di, sf, si, sx - dx, sy - dy)
            code = local(destination, selections)
            boxes[(pattern, code, dx < 13)].add((dx, dy))
            pattern_codes[pattern].add(code)
            pip = "%s.%s" % (source, destination)
            if pip not in strict:
                seen[pip].add((dx, dy, cfg, tuple(selections)))
    hops_out = {pip: next(iter(codes)) for pip, codes in seen.items() if len(codes) == 1}
    owners = collections.defaultdict(set)
    for (dx, dy, df, di, sf, sx, sy, si), pair in clean.items():
        if sf in SOURCES:
            owners[(dx, dy, df, di, tuple(pair))].add((sf, sx, sy, si))
    for pip, (_x, _y, _cfg, selections) in hops_out.items():
        source, destination = pip.split(".")
        dx, dy, df, di = parse(destination)
        sx, sy, sf, si = parse(source)
        owners[(dx, dy, df, di, local(destination, selections))].add((sf, sx, sy, si))
    refused = set()
    for row in csv.DictReader(open(os.path.join(V.ROOT, "agamemnon", "chipdb",
                                                "congestion_marginal_edges.csv"))):
        match = re.match(r"(\w+?)(\d+)@(\d+),(\d+)->(\w+?)(\d+)@(\d+),(\d+)$", row["edge"])
        if match:
            refused.add("X%sY%s_%s%02d.X%sY%s_%s%02d" % (
                match.group(3), match.group(4), match.group(1), int(match.group(2)),
                match.group(7), match.group(8), match.group(5), int(match.group(6))))
    # AGaMEMnon withdrew some RMUX -> RMUX translations and refuses them in any image.
    conflicts = routing_selectors.rmux_identity_conflicts(clean)
    kept = {}
    for pip, code in hops_out.items():
        source, destination = pip.split(".")
        dx, dy, df, di = parse(destination)
        if (len(owners[(dx, dy, df, di, local(destination, code[3]))]) == 1 and pip not in refused
                and not routing_selectors.nonportable_translation(
                    clean, source, destination, identity_conflicts=conflicts)):
            kept[pip] = code
    exact = len(kept)
    relative, _ = routing_selectors.relative_edges(clean)
    for pip in strict:
        source, destination = pip.split(".")
        if not (WIRE.match(source) and WIRE.match(destination)):
            continue
        sx, sy, sf, si = parse(source)
        dx, dy, df, di = parse(destination)
        pair = relative.get((df, di, sf, si, dx - sx, dy - sy)) if df in WIDTH else None
        if pair is not None:
            owners[(dx, dy, df, di, tuple(pair))].add((sf, sx, sy, si))
    copies = {}
    for (pattern, code, _left), tiles in boxes.items():
        if len(pattern_codes[pattern]) != 1 or len(tiles) < 2:
            continue
        df, di, sf, si, ox, oy = pattern
        for dx in range(min(x for x, _ in tiles), max(x for x, _ in tiles) + 1):
            for dy in range(min(y for _, y in tiles), max(y for _, y in tiles) + 1):
                sx, sy = dx + ox, dy + oy
                if not (logic(dx, dy) and logic(sx, sy)) or min(sx, dx) < 13 < max(sx, dx):
                    continue
                source = "X%dY%d_%s%02d" % (sx, sy, sf, si)
                destination = "X%dY%d_%s%02d" % (dx, dy, df, di)
                pip = "%s.%s" % (source, destination)
                if (pip in strict or pip in kept or pip in refused or source not in wires
                        or destination not in wires or routing_selectors.nonportable_translation(
                            clean, source, destination, identity_conflicts=conflicts)):
                    continue
                group = PER_GROUP[df]
                block = WIDTH[df] * (di % group)
                copies[pip] = (dx, dy, "CFG_%s%d" % (df, di // group), tuple(v + block for v in code))
                owners[(dx, dy, df, di, code)].add((sf, sx, sy, si))
    for pip, value in copies.items():
        dx, dy, df, di = parse(pip.split(".")[1])
        if len(owners[(dx, dy, df, di, local(pip.split(".")[1], value[3]))]) == 1:
            kept[pip] = value
    with open(sys.argv[1], "w", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["pip", "cfg_x", "cfg_y", "cfg", "selections"])
        for pip in sorted(kept):
            x, y, cfg, selections = kept[pip]
            writer.writerow([pip, x, y, cfg, " ".join(map(str, selections))])
    print("codewords AGaMEMnon already has: %s" % dict(agreement))
    print("hops outside the strict graph: %d seen, %d kept" % (len(seen), exact))
    print("copied within witnessed boxes: %d" % (len(kept) - exact))


if __name__ == "__main__":
    main()
