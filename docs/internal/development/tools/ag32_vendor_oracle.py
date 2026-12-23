#!/usr/bin/env python3
"""Ask AGM Supra which logic-fabric hops exist, and with which selector bits.

    ag32_vendor_oracle.py sweep <base work dir> <net> <results.csv> <Supra work dir>...
    ag32_vendor_oracle.py table <results.csv> <out.csv>
    ag32_vendor_oracle.py controls <results.csv> <out.csv>

Supra builds its routing graph in code; no file it ships lists the mux inputs. But its LOAD
flow takes the paths in `alta_db/route.tx` without checking them, and its bitgen then writes
selector bits only for hops that are in its graph, with the exact codeword. So a path made of
candidate hops is a question, and the bitstream is the answer: a destination whose mux bits
are set has that source as an input, and an empty mux means the hop does not exist.

Bitgen keeps only the last segment of each net, so `sweep` appends one long segment to <net>
of a finished build: a chain of nodes in which every consecutive pair is a candidate. Invalid
links are skipped, not fatal, so one LOAD tests one candidate per node (~15,000 per run, a few
seconds each). Use a nearly empty design as the base so few nodes are taken; a design that
only buffers one pin to another works, with its single net as <net>. The base work dir must
be a complete build (setup, map and batch), not a pruned one.

Candidates are the strict graph's logic hops, plus every hop pattern seen in the given Supra
builds and in earlier results, tried at every tile: a selector input is a fixed track, but
tracks are cut off near the edges and the x = 13 column, so a pattern seen anywhere is tried
everywhere and Supra says where it holds. `sweep` repeats until every candidate is answered
and records each answer in <results.csv> (rerunning resumes and adds new patterns).

`table` writes `q32_vendor_hops.csv` rows for confirmed hops the strict graph lacks: any routing
mux (`field` gives each tile kind's selector layout), RMUX or
OMUX sources, a two-hot codeword, no other confirmed source of the destination with the same
codeword, not refused and not a withdrawn translation.

`controls` writes `q32_control_edges.csv`, the logic-tile clock-enable hops that
`tile_control_edges.csv` lacks (Q32 builds load both): a
source into one of a tile's four CtrlMUX inputs (codeword checked against
`ctrlmux_source_sel.csv`) and CtrlMUX onto a TileClkEnMUX line. The sweep asks these too.

Environment: as for ag32_vendor_route.py (AGAMEMNON_ROOT, AG32_SUPRA_AF, AG32_SUPRA_RUN).
"""
import collections
import csv
import os
import re
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import ag32_vendor_hops as H  # noqa: E402
import ag32_vendor_route as V  # noqa: E402
from agamemnon.engine import default_frame, lzw_codec  # noqa: E402
from agamemnon.engine import control_encode, routing_selectors  # noqa: E402

GRAPH = os.path.join(H.ENGINE, "uarch", "agrv2k", "devdb_strict_pcf")
STATE = re.compile(r'^(\s+\d+:\d+:#\d+ "([^"]+)"\s+: \d+ - )\d+ \S+ (.*)$')
TWO_HOT = ({(a, b) for a in range(7) for b in (7, 8, 9)}
           | {(a, b) for a in range(9) for b in (9, 10, 11)})


def field(destination):
    """(cfg tile x, y, cfg name, first selection, width) of a destination mux, or None.

    Logic tiles and the x = 13 and x = 21 columns hold six 10-bit RMUX fields (four 12-bit IMUX
    fields) per CFG group in the destination's own tile. The pad ring's RMUX fields are eight per
    group: 7 bits wide in the side columns, 6 bits wide in the top and bottom rows, whose fields
    sit in the tile to the west.
    """
    x, y, family, index = H.parse(destination)
    if family == "CtrlMUX":
        return (x, y, "CFG_CTRLMUX", 12 * index, 12)
    if family == "RMUX" and x in (0, 22):
        width, per_group, tile = 7, 8, (x, y)
    elif family == "RMUX" and y in (0, 13):
        width, per_group, tile = 6, 8, (x - 1, y)
    elif family in H.WIDTH:
        width, per_group, tile = H.WIDTH[family], H.PER_GROUP[family], (x, y)
    else:
        return None
    return tile + ("CFG_%s%d" % (family, index // per_group), width * (index % per_group), width)


def read(image, features, destination):
    if H.WIRE.match(destination) and H.parse(destination)[2] == "TileClkEnMUX":
        x, y, _family, line = H.parse(destination)
        if x == 13:
            return ()
        bits = [control_encode.ControlAssignment(x, y, "clock_enable", line, source).bit()
                for source in ("ctrl_a", "ctrl_b")]
        return tuple(i for i, (byte, mask) in enumerate(bits) if image[byte] & mask)
    found = field(destination) if H.WIRE.match(destination) else None
    if found is None:
        return ()
    x, y, cfg, first, width = found
    cells = [features.get((x, y, "%s[%d]" % (cfg, selection)))
             for selection in range(first, first + width)]
    return tuple(first + i for i, cell in enumerate(cells) if cell and image[cell[0]] & cell[1])


def key(label):
    return re.sub(r"^\w+\((\d+),(\d+)\):(\w+?)(\d+)$", r"X\1Y\2_\3\4", label)


def append_chain(text, ids, net, chain):
    """route.tx with chain[1:] as <net>'s last segment, driven from chain[0]."""
    taken = set(chain[1:])
    out, lines, index = [], text.split("\n"), 0
    while index < len(lines):
        line = lines[index]
        header = re.match(r'^ net : #\d+ - "(.*)"$', line)
        if header and header.group(1) == net:
            out.append(line)
            index += 1
            sections, mode = {}, None
            while index < len(lines) and not lines[index].startswith((" net :", "Skews")):
                header = re.match(r"^  (path|steiner|segment|reached) : ", lines[index])
                if header:
                    mode = header.group(1)
                    sections[mode] = []
                else:
                    sections[mode].append(lines[index])
                index += 1
            sections["path"] += ['   %s "%s"' % ids[node] for node in chain[1:]]
            sections["steiner"].append('   %s "%s"' % ids[chain[0]])
            sections["segment"].append("   %d" % (len(chain) - 1))
            for name in ("path", "steiner", "segment", "reached"):
                out.append("  %s : %d" % (name, len(sections[name])))
                out += sections[name]
            continue
        state = STATE.match(line)
        if state and key(state.group(2)) in taken:
            line = state.group(1) + "1 %s " % V.USED_COST + state.group(3)
        out.append(line)
        index += 1
    return "\n".join(out)


def ask(base, net, chain, tables, features):
    """{(source, destination): selections or ()} for consecutive pairs of chain."""
    text = V.read_route(base, tables)
    _, ids = V.nets(text)
    work = base.rstrip("/") + ".oracle"
    shutil.rmtree(work, ignore_errors=True)
    shutil.copytree(base, work)
    with open(os.path.join(work, "alta_db", "route.tx"), "wb") as stream:
        stream.write(V.codec.encode(append_chain(text, ids, net, chain).encode("latin1"), tables))
    for stale in ("top.bin", "top_routed.v"):
        if os.path.exists(os.path.join(work, stale)):
            os.remove(os.path.join(work, stale))
    for _attempt in range(5):  # a fresh copy is sometimes not yet visible to the container
        time.sleep(2)
        subprocess.run(os.environ["AG32_SUPRA_RUN"].split() + [
            work, "af --batch --mode NATIVE --seed 666 --flow LOAD >load.log 2>&1"],
            check=False, timeout=3600)
        if os.path.exists(os.path.join(work, "top.bin")):
            break
    else:
        sys.exit("Supra wrote no bitstream; see %s/load.log" % work)
    image = bytes(lzw_codec.decode(open(os.path.join(work, "top.bin"), "rb").read()[8:]))[:99936]
    shutil.rmtree(work)
    answers = {}
    for source, destination in zip(chain, chain[1:]):
        answers[(source, destination)] = read(image, features, destination)
    return answers


def load(path):
    if not os.path.exists(path):
        return {}
    return {(row["source"], row["destination"]): tuple(int(v) for v in row["selections"].split())
            for row in csv.DictReader(open(path))}


def save(path, results):
    with open(path, "w", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["source", "destination", "selections"])
        for (source, destination), selections in sorted(results.items()):
            writer.writerow([source, destination, " ".join(map(str, selections))])


def candidates(ids, taken, workdirs, results, tables):
    patterns = collections.defaultdict(set)

    def learn(source, destination):
        sx, sy, sf, si = H.parse(source)
        dx, dy, df, di = H.parse(destination)
        patterns[(df, di)].add((sf, si, sx - dx, sy - dy))

    for row in csv.DictReader(open(os.path.join(H.ENGINE, "ctrlmux_source_sel.csv"))):
        patterns[("CtrlMUX", int(row["ctrl_instance"]))].add(
            (re.match(r"[A-Za-z]+", row["source_res"]).group(), int(row["source_res"][4:]), 0, 0))
    for line, instances in ((0, (2, 3)), (1, (0, 1))):
        patterns[("TileClkEnMUX", line)] |= {("CtrlMUX", n, 0, 0) for n in instances}
    out = set()
    for row in csv.DictReader(open(os.path.join(GRAPH, "dev_pips.csv"))):
        if (row["type"] == "ROUTE" and H.WIRE.match(row["src"]) and H.WIRE.match(row["dst"])
                and H.parse(row["src"])[2] in H.SOURCES and H.parse(row["dst"])[2] in H.WIDTH):
            out.add((row["src"], row["dst"]))
    for workdir in workdirs:
        for source, destination in H.hops(V.read_route(workdir, tables)):
            if H.WIRE.match(source) and H.WIRE.match(destination):
                learn(source, destination)
    for (source, destination), selections in results.items():
        if selections:
            learn(source, destination)
    for destination in ids:
        if not H.WIRE.match(destination):
            continue
        x, y, family, index = H.parse(destination)
        for sf, si, ox, oy in patterns.get((family, index), ()):
            out.add(("X%dY%d_%s%02d" % (x + ox, y + oy, sf, si), destination))
    return {pair for pair in out if pair[0] in ids and pair[1] in ids
            and pair[0] not in taken and pair[1] not in taken}


def chains(todo):
    """Node-disjoint paths covering as many untested pairs as possible, joined into one chain."""
    following = collections.defaultdict(list)
    for source, destination in todo:
        following[source].append(destination)
    used, chain = set(), []
    for start in list(following):
        if start in used:
            continue
        path = [start]
        used.add(start)
        while True:
            step = next((d for d in following.get(path[-1], ()) if d not in used), None)
            if step is None:
                break
            path.append(step)
            used.add(step)
        if len(path) > 1:
            chain += path
    return chain


def sweep(base, net, results_path, workdirs):
    tables = V.banks()
    _, features = default_frame._feature_map()
    text = V.read_route(base, tables)
    paths, ids = V.nets(text)
    if net not in paths:
        sys.exit("no net %r in %s" % (net, base))
    taken = {node for path in paths.values() for node in path}
    results = load(results_path)
    while True:
        todo = [pair for pair in candidates(ids, taken, workdirs, results, tables) if pair not in results]
        if not todo:
            break
        while todo:
            chain = chains(todo)
            answers = ask(base, net, chain, tables, features)
            results.update(answers)
            save(results_path, results)
            todo = [pair for pair in todo if pair not in results]
            print("asked %d, %d exist, %d candidates left" % (
                len(answers), sum(1 for v in answers.values() if v), len(todo)), flush=True)
    print("%d answers, %d hops exist" % (len(results), sum(1 for v in results.values() if v)))


def table(results_path, out_path):
    results = {pair: v for pair, v in load(results_path).items() if v}
    clean = routing_selectors.load_clean_edges(str(default_frame.CHIPDB_ROOT))
    conflicts = routing_selectors.rmux_identity_conflicts(clean)
    injected = os.path.join(H.ENGINE, "q32_vendor_hops.csv")
    current = list(csv.DictReader(open(injected))) if os.path.exists(injected) else []
    have = {row["pip"] for row in current}
    strict = {row["name"] for row in csv.DictReader(open(os.path.join(GRAPH, "dev_pips.csv")))}
    wires = {row["name"] for row in csv.DictReader(open(os.path.join(GRAPH, "dev_wires.csv")))}
    refused = set()
    for row in csv.DictReader(open(os.path.join(V.ROOT, "agamemnon", "chipdb",
                                                "congestion_marginal_edges.csv"))):
        match = re.match(r"(\w+?)(\d+)@(\d+),(\d+)->(\w+?)(\d+)@(\d+),(\d+)$", row["edge"])
        if match:
            refused.add("X%sY%s_%s%02d.X%sY%s_%s%02d" % (
                match.group(3), match.group(4), match.group(1), int(match.group(2)),
                match.group(7), match.group(8), match.group(5), int(match.group(6))))
    owners = collections.Counter((d, v) for (_s, d), v in results.items())
    rows, why = [], collections.Counter()
    for (source, destination), selections in sorted(results.items()):
        pip = "%s.%s" % (source, destination)
        if not (H.WIRE.match(source) and H.WIRE.match(destination)) or pip in strict or pip in have:
            why["known"] += 1
            continue
        sx, sy, sf, si = H.parse(source)
        dx, dy, df, di = H.parse(destination)
        place = field(destination)
        ring = dx in (0, 22) or dy in (0, 13)
        if sf not in H.SOURCES or place is None:
            why["not a routing mux"] += 1
        elif (len(selections) != 2 if ring else H.local(destination, selections) not in TWO_HOT) \
                or owners[(destination, selections)] > 1:
            why["ambiguous codeword"] += 1
        elif source not in wires or destination not in wires or pip in refused:
            why["refused or not in the graph"] += 1
        elif routing_selectors.nonportable_translation(clean, source, destination,
                                                       identity_conflicts=conflicts):
            why["withdrawn translation"] += 1
        else:
            rows.append([pip, place[0], place[1], place[2],
                         " ".join(map(str, selections))])
            why["added"] += 1
    with open(out_path, "w", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(["pip", "cfg_x", "cfg_y", "cfg", "selections"])
        for row in current:
            writer.writerow([row["pip"], row["cfg_x"], row["cfg_y"], row["cfg"], row["selections"]])
        writer.writerows(rows)
    print(dict(why), "->", len(current) + len(rows), "rows")


def controls(results_path, out_path):
    """q32_control_edges.csv: confirmed logic-tile enable hops tile_control_edges.csv lacks."""
    results = load(results_path)
    codewords = {(int(row["ctrl_instance"]), row["source_res"]): (int(row["sel_lo"]), int(row["sel_hi"]))
                 for row in csv.DictReader(open(os.path.join(H.ENGINE, "ctrlmux_source_sel.csv")))}
    path = os.path.join(H.ENGINE, "tile_control_edges.csv")
    current = list(csv.DictReader(open(path)))
    have = {(row["src_x"], row["src_y"], row["src_res"], row["dst_x"], row["dst_y"], row["dst_res"])
            for row in current}
    rows, why = [], collections.Counter()
    for (source, destination), selections in sorted(results.items()):
        if not (H.WIRE.match(source) and H.WIRE.match(destination)):
            continue
        sx, sy, sf, si = H.parse(source)
        dx, dy, df, di = H.parse(destination)
        if df not in ("CtrlMUX", "TileClkEnMUX"):
            continue
        if not selections:
            why["absent"] += 1
            continue
        if dx == 13:
            why["BRAM column"] += 1
            continue
        if df == "CtrlMUX":
            expected = codewords.get((di, "%s%02d" % (sf, si)), ())
            cfg = "CFG_CTRLMUX[%d,%d]" % selections if len(selections) == 2 else None
        else:
            expected = ({2: 0, 3: 1, 0: 0, 1: 1}[si],)
            cfg = "CFG_TILECLKENMUX[%d]" % selections[0]
        if selections != expected:
            why["codeword disagrees"] += 1
            print("disagree", source, destination, selections, expected)
            continue
        if (str(sx), str(sy), "%s%02d" % (sf, si), str(dx), str(dy), "%s%02d" % (df, di)) in have:
            why["known"] += 1
            continue
        rows.append(["LogicTILE", sx, sy, "%s%02d" % (sf, si), "LogicTILE", dx, dy,
                     "%s%02d" % (df, di), cfg, "vendor-oracle", "observed"])
        why["added"] += 1
    with open(out_path, "w", newline="") as stream:
        writer = csv.writer(stream, lineterminator="\n")
        writer.writerow(list(current[0]))
        writer.writerows(rows)
    print(dict(why), "->", len(rows), "rows")


def main():
    if len(sys.argv) >= 5 and sys.argv[1] == "sweep":
        sweep(sys.argv[2], sys.argv[3], sys.argv[4], sys.argv[5:])
    elif len(sys.argv) == 4 and sys.argv[1] == "table":
        table(sys.argv[2], sys.argv[3])
    elif len(sys.argv) == 4 and sys.argv[1] == "controls":
        controls(sys.argv[2], sys.argv[3])
    else:
        sys.exit(__doc__)


if __name__ == "__main__":
    main()
