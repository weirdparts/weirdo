"""Research index over the editable AGRV2K tables. Requires Python 3.11+."""

import argparse
import csv
import hashlib
import json
import os
import re
import sqlite3
import sys
import tempfile
from functools import lru_cache
from pathlib import Path

if sys.version_info < (3, 11):
    sys.exit("weirdo chipdb requires Python 3.11 or newer")
import tomllib

DATA = Path("crates/weird-agrv2k/data")
MODEL = Path("devices/agrv2k")
COORDS = ("", "src_", "dst_", "cfg_", "pad_", "edge_", "entry_", "feed_", "approach_")
WIRE = re.compile(r"X(\d+)Y(\d+)_(\w+)")
HOP = re.compile(r"(X\d+Y\d+_(?:RMUX|OMUX|IMUX)\d+)\.(X\d+Y\d+_(?:RMUX|IMUX)\d+)")
BAN = re.compile(r"(\w+)@(\d+),(\d+)->(\w+)@(\d+),(\d+)")
KINDS = {"observed", "inferred", "usage", "vendor", "corpus", "silicon",
         "retired", "dead", "unsupported", "absent", "open", "architecture"}


def require(condition, message):
    if not condition:
        raise ValueError(message)


def read_toml(path):
    with path.open("rb") as file:
        return tomllib.load(file)


def catalog(root):
    schemas = {}
    for file in sorted((root / MODEL / "tables").glob("*.toml")):
        for group in read_toml(file)["csv"]:
            for path in group["files"]:
                name = Path(path).stem
                require(name not in schemas, f"duplicate table {name}")
                schemas[name] = (path, file.stem, group["header"].split(","))
    found = {str(p.relative_to(root / DATA)) for p in (root / DATA).rglob("*.csv")}
    delta = found ^ {path for path, _, _ in schemas.values()}
    require(not delta, f"unlisted or missing CSVs: {sorted(delta)}")
    return schemas


def identifier(name):
    require(re.fullmatch(r"[A-Za-z0-9_]*", name), f"invalid identifier {name!r}")
    return f'"{name}"'


def read_rows(path, header, model):
    # Keep text, record order and physical source lines even for multiline rows.
    coords = [(header.index(prefix + axis), model[size])
              for prefix in COORDS for axis, size in (("x", "columns"), ("y", "rows"))
              if prefix + axis in header]
    with path.open(encoding="utf8", newline="") as file:
        comments = 0
        while True:
            start = file.tell()
            if not file.readline().startswith("#"):
                file.seek(start)
                break
            comments += 1
        reader = csv.reader(file, strict=True)
        require(next(reader, None) == header, f"{path}: header differs from catalog")
        line = comments + reader.line_num + 1
        for row in reader:
            current = line
            line = comments + reader.line_num + 1
            if not row:
                continue
            if len(row) != len(header):
                raise ValueError(f"{path}:{current}: expected {len(header)} fields, got {len(row)}")
            for i, bound in coords:
                if row[i] and (not row[i].isascii() or not row[i].isdecimal() or int(row[i]) >= bound):
                    raise ValueError(f"{path}:{current}: invalid {header[i]}={row[i]!r}")
            yield (current, *row)


def import_table(db, root, name, spec, model):
    path, topic, header = spec
    table = identifier("raw_" + name)
    columns = ", ".join(identifier(col or "_trailing") + " TEXT" for col in header)
    db.execute(f"CREATE TABLE {table} (_line INTEGER PRIMARY KEY, {columns})")
    placeholders = ",".join("?" for _ in range(len(header) + 1))
    rows = read_rows(root / DATA / path, header, model)
    count = db.executemany(f"INSERT INTO {table} VALUES ({placeholders})", rows).rowcount
    db.execute("INSERT INTO sources VALUES (?,?,?,?)", (name, path, topic, count))


def bit(byte, mask, model):
    b, m = int(byte), int(mask)
    require(0 <= b < model["payload_bytes"] and m in (1, 2, 4, 8, 16, 32, 64, 128),
            f"invalid bit byte={byte}, mask={mask}")
    return b, m


def validate_cells(db, model, wires):
    cells = {}
    for name in model["bitstream"]["cells"]:
        seen = set()
        owners = {}
        for line, x, y, mux, sel, byte, mask, *_ in db.execute(
                "SELECT * FROM " + identifier("raw_" + name)):
            key = int(x), int(y), mux, int(sel)
            if not mux or key[3] < 0 or key in seen:
                raise ValueError(f"{name}:{line}: duplicate or invalid selector {key}")
            seen.add(key)
            value = bit(byte, mask, model)
            if value in owners:
                raise ValueError(f"{name}:{line}: bit {value} already assigned at line {owners[value]}")
            owners[value] = line
            if name == "pips_full":
                cells[key] = value
    for name in model["bitstream"]["clock_bits"]:
        seen = set()
        for line, src, dst, byte, mask, value in db.execute(
                "SELECT * FROM " + identifier("raw_" + name)):
            key = wire(src, model), wire(dst, model), bit(byte, mask, model)
            require(key[0] in wires and key[1] in wires and value in ("0", "1") and key not in seen,
                    f"{name}:{line}: invalid or duplicate clock bit {key}")
            seen.add(key)
            db.execute("INSERT INTO observations VALUES (?,?,?,?,?)",
                       (key[0], key[1], "encoding", name, line))
    db.execute("CREATE INDEX selector ON raw_pips_full(x,y,mux,sel)")
    return cells


@lru_cache(maxsize=131072)
def endpoint(x, y, res):
    # Match RoutingShared::norm_edge, preserving names like alta_ioreg01.
    if not res:
        raise ValueError("empty routing resource")
    match = re.fullmatch(r"([A-Za-z]+)([0-9]+)", res)
    if match:
        res = match[1] + str(int(match[2]))
    return f"X{int(x)}Y{int(y)}_{res}"


def wire(text, model):
    match = WIRE.fullmatch(text)
    require(match and int(match[1]) < model["columns"] and int(match[2]) < model["rows"],
            f"invalid wire {text!r}")
    return endpoint(*match.groups())


def hop_observations(db, model, cells):
    seen = set()
    for line, pip, x, y, cfg, selections in db.execute("SELECT * FROM raw_q32_vendor_hops"):
        match = HOP.fullmatch(pip)
        require(match, f"q32_vendor_hops:{line}: malformed pip {pip}")
        src, dst = (wire(w, model) for w in match.groups())
        sels = tuple(map(int, selections.split()))
        require((src, dst) not in seen and len(set(sels)) == len(sels) == 2,
                f"q32_vendor_hops:{line}: duplicate hop or invalid codeword {pip}")
        seen.add((src, dst))
        for sel in sels:
            key = int(x), int(y), cfg, sel
            require(key in cells, f"q32_vendor_hops:{line}: unknown pips_full selector {key}")
        yield src, dst, line


def observations(db, name, role, labels, model, cells):
    table = identifier("raw_" + name)
    if name == "q32_vendor_hops":
        for src, dst, line in hop_observations(db, model, cells):
            yield src, dst, role, name, line
    elif role in {"dead", "absent", "unsupported"}:
        for line, edge in db.execute(f"SELECT _line,edge FROM {table}"):
            match = BAN.fullmatch(edge)
            require(match, f"{name}:{line}: malformed edge {edge}")
            a, x, y, b, u, v = match.groups()
            yield wire(f"X{x}Y{y}_{a}", model), wire(f"X{u}Y{v}_{b}", model), role, name, line
    else:
        tag = "source" if role == "by_source" else "NULL"
        sql = f"SELECT _line,src_x,src_y,src_res,dst_x,dst_y,dst_res,{tag} FROM {table}"
        for line, x, y, a, u, v, b, source in db.execute(sql):
            kind = labels.get(source) if role == "by_source" else role
            if kind not in KINDS:
                raise ValueError(f"{name}:{line}: unclassified source {source!r}")
            yield endpoint(x, y, a), endpoint(u, v, b), kind, name, line


def validate_profile(root, model):
    spec = model["qualification"]
    profile = json.loads((root / DATA / spec["record"]).read_text())
    require(profile["schema"] == 1 and profile["admitted"] is True
            and profile["device"] == model["device"] + spec["package"]
            and profile["profile"] == spec["profile"]
            and profile["maximum_input_hz"] == spec["maximum_input_hz"]
            and all(profile["hardware_witness"][k] == spec[k] for k in ("pin", "buffer")),
            "qualification profile disagrees with device.toml")

    def references(obj):
        if isinstance(obj, dict):
            for key, value in obj.items():
                if key == "record" or key.endswith("_record"):
                    require((root / value).is_file(), f"missing qualification record {value}")
                references(value)
        elif isinstance(obj, list):
            for value in obj:
                references(value)
    references(profile)


def checked_edges(rows, wires):
    for row in rows:
        src, dst, _, name, line = row
        if src not in wires or dst not in wires:
            raise ValueError(f"{name}:{line}: unknown wire in {src} -> {dst}")
        yield row


def populate(db, root):
    model = read_toml(root / MODEL / "device.toml")
    require(model["schema"] == 1 and model["device"] == "AGRV2K", "unknown device schema")
    require(set(model["packages"]) == {"Q32", "L48", "L64", "L100"}, "unexpected package set")
    evidence = read_toml(root / MODEL / "evidence.toml")
    schemas = catalog(root)
    validate_profile(root, model)
    db.executescript("""
        CREATE TABLE sources(name TEXT PRIMARY KEY, path TEXT UNIQUE, topic TEXT, rows INTEGER);
        CREATE TABLE documents(path TEXT PRIMARY KEY, content TEXT);
        CREATE TABLE pins(package TEXT, pin TEXT, x INTEGER, y INTEGER, z INTEGER, edge TEXT,
                          PRIMARY KEY(package,pin), UNIQUE(package,x,y,z));
        CREATE TABLE observations(src TEXT, dst TEXT, kind TEXT, source_table TEXT, line INTEGER);
    """)
    for p in sorted((root / DATA).rglob("*.json")):
        content = p.read_text(encoding="utf8")
        json.loads(content)
        db.execute("INSERT INTO documents VALUES (?,?)", (str(p.relative_to(root / DATA)), content))
    for name, spec in schemas.items():
        import_table(db, root, name, spec, model)
    for package, name in model["packages"].items():
        for line, pin, x, y, z, edge in db.execute("SELECT * FROM " + identifier("raw_" + name)):
            require(re.fullmatch(r"PIN_[1-9][0-9]*", pin) and int(pin[4:]) <= int(package[1:])
                    and x and y and z.isdecimal() and edge in {"TOP", "BOTTOM", "LEFT", "RIGHT"},
                    f"{name}:{line}: invalid pad {pin}")
            db.execute("INSERT INTO pins VALUES (?,?,?,?,?,?)", (package, pin, x, y, z, edge))
    wires = {endpoint(x, y, res) for x, y, res in db.execute("SELECT x,y,resource FROM raw_wires")}
    require(len(wires) == db.execute("SELECT count(*) FROM raw_wires").fetchone()[0],
            "duplicate wire after resource normalization")
    cells = validate_cells(db, model, wires)
    labels = {}
    for kind, values in evidence["labels"].items():
        for source in values:
            require(source not in labels and kind in KINDS, f"invalid evidence label {source}")
            labels[source] = kind
    require({"q32_vendor_hops", "dead_edges_silicon", "unsupported_selector_edges",
             "rrg_edges_full", "conduction_retired_by_conviction"} <= evidence["edges"].keys(),
            "missing routing evidence source")
    for name, role in evidence["edges"].items():
        require(role in KINDS | {"by_source"}, f"unknown evidence kind {role}")
        db.executemany("INSERT INTO observations VALUES (?,?,?,?,?)",
                       checked_edges(observations(db, name, role, labels, model, cells), wires))
    del cells, wires
    db.executescript("""
        CREATE TABLE evidence_counts AS SELECT kind,count(*) AS n FROM observations GROUP BY kind;
        CREATE INDEX observation_edge ON observations(src,dst,kind);
        CREATE TABLE routing_edges AS
        SELECT src,dst, max(kind='vendor') AS vendor_observed,
               max(kind='silicon') AS silicon_witness, max(kind='dead') AS silicon_dead,
               max(kind='corpus') AS in_corpus, max(kind='usage') AS used,
               max(kind='observed') AS observed, max(kind='inferred') AS inferred,
               max(kind='encoding') AS clock_encoding, max(kind='unsupported') AS unsupported,
               max(kind='absent') AS vendor_absent, max(kind='retired') AS retired
        FROM observations GROUP BY src,dst;
        CREATE UNIQUE INDEX outgoing ON routing_edges(src,dst);
        CREATE INDEX incoming ON routing_edges(dst,src);
        CREATE VIEW conflicts AS SELECT * FROM routing_edges
        WHERE (silicon_dead OR unsupported) AND (silicon_witness OR vendor_observed OR in_corpus);
        CREATE VIEW uncorroborated AS SELECT * FROM routing_edges
        WHERE observed AND NOT (used OR silicon_witness OR vendor_observed OR in_corpus);
        CREATE VIEW unverified AS SELECT * FROM routing_edges
        WHERE vendor_observed AND NOT (silicon_witness OR silicon_dead OR unsupported);
    """)
    contradiction = db.execute("""
        SELECT src, dst FROM routing_edges
        WHERE silicon_witness AND (silicon_dead OR retired) LIMIT 1
    """).fetchone()
    require(not contradiction, f"retired/dead edge has active silicon evidence: {contradiction}")


def audit(db, root):
    # Review exact sets, so swapping two edges cannot pass a count-only check.
    reviewed = read_toml(root / MODEL / "evidence.toml")["review"]
    changes = []
    for view in ("conflicts", "uncorroborated"):
        digest = hashlib.sha256()
        for row in db.execute(f"SELECT src,dst FROM {view} ORDER BY src,dst"):
            digest.update(f"{row[0]}.{row[1]}\n".encode())
        if digest.hexdigest() != reviewed[view]:
            changes.append(f"{view} changed ({digest.hexdigest()})")
    require(not changes, ", ".join(changes) + ". Review the affected edges before updating evidence.toml")


def fingerprint(root):
    # Hash the actual tool in both the embedded CLI and standalone test runs.
    code = (Path(__file__).read_bytes() if "__file__" in globals()
            else sys.orig_argv[sys.orig_argv.index("-c") + 1].encode())
    digest = hashlib.sha256(code)
    files = [*(root / MODEL).rglob("*.toml"), *(root / DATA).rglob("*.csv"),
             *(root / DATA).rglob("*.json")]
    for file in sorted(files):
        digest.update(str(file.relative_to(root)).encode() + b"\0")
        digest.update(hashlib.sha256(file.read_bytes()).digest())
    return digest.hexdigest()


def open_index(root, rebuild):
    path = root / "target/chipdb/agrv2k.sqlite"
    path.parent.mkdir(parents=True, exist_ok=True)
    version = fingerprint(root)

    def reader():
        db = sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)
        db.row_factory = sqlite3.Row
        db.execute("PRAGMA trusted_schema=OFF")
        return db

    if path.exists() and not rebuild:
        db = None
        try:
            db = reader()
            row = db.execute("SELECT digest FROM build").fetchone()
            if row and row[0] == version:
                return db
        except sqlite3.DatabaseError:
            pass
        if db is not None:
            db.close()
    print(f"Indexing AGRV2K into {path}", file=sys.stderr)
    # No reader sees a half-imported graph. Only the disposable copy is writable.
    with tempfile.TemporaryDirectory(dir=path.parent) as temp:
        tmp = Path(temp) / "new.sqlite"
        db = sqlite3.connect(tmp)
        try:
            db.execute("PRAGMA journal_mode=OFF")
            db.execute("PRAGMA synchronous=OFF")
            db.execute("PRAGMA cache_size=-128000")
            populate(db, root)
            require(fingerprint(root) == version, "device files changed during import, retry")
            db.execute("CREATE TABLE build(digest TEXT)")
            db.execute("INSERT INTO build VALUES (?)", (version,))
            db.commit()
            require(db.execute("PRAGMA quick_check").fetchone()[0] == "ok", "invalid SQLite index")
        finally:
            db.close()
        os.replace(tmp, path)
    return reader()


def inspect_tile(db, tile, model):
    match = re.fullmatch(r"X(\d+)Y(\d+)", tile)
    require(match, "expected a tile such as X13Y4")
    x, y = (str(int(n)) for n in match.groups())
    tile = f"X{x}Y{y}"
    wire(tile + "_tile", model)
    tiles = db.execute("SELECT tile,count(*) FROM raw_wires WHERE x=? AND y=? GROUP BY tile", (x, y))
    groups = [f"{kind} ({n} wires)" for kind, n in tiles]
    require(groups, f"no wires recorded at {tile}")
    print(tile, ", ".join(groups))
    for p in db.execute("SELECT package,pin,z,edge FROM pins WHERE x=? AND y=? ORDER BY package,z", (x, y)):
        print(" ", *p)
    for r in db.execute("SELECT * FROM raw_clock_reach_silicon_negative WHERE x=? AND y=?", (x, y)):
        print(f"  Clock exclusion {r['defect']} {r['clock_domain']} at {r['sysclk_mhz']} MHz")
    for key, direction in [("src", "outgoing"), ("dst", "incoming")]:
        row = db.execute(f"""SELECT count(*),total(silicon_witness),total(silicon_dead)
                             FROM routing_edges WHERE {key} GLOB ?""", (tile + "_*",)).fetchone()
        print(f"  {direction}: {row[0]} edges, {int(row[1])} silicon witnesses, {int(row[2])} dead")


def explain(db, resource, model, limit):
    parts = resource.split(".")
    require(len(parts) in (1, 2), "expected a wire or SRC.DST")
    src = wire(parts[0], model)
    if len(parts) == 2:
        where, args = "src=? AND dst=?", (src, wire(parts[1], model))
    else:
        where, args = "src=? OR dst=?", (src, src)
    count = db.execute(f"SELECT count(*) FROM routing_edges WHERE {where}", args).fetchone()[0]
    require(count, f"no routing observations for {resource}")
    print(f"Showing {min(count, limit)} of {count} matching connections")
    edges = db.execute(f"""SELECT src,dst FROM routing_edges WHERE {where}
                            ORDER BY silicon_dead DESC,unsupported DESC,clock_encoding DESC,
                                     silicon_witness DESC,vendor_observed DESC,src,dst LIMIT ?""", (*args, limit))
    for edge in edges:
        print(f"{edge['src']} -> {edge['dst']}")
        observations_sql = """
            SELECT kind,source_table,line,path FROM observations JOIN sources ON source_table=name
            WHERE src=? AND dst=? ORDER BY kind,source_table,line"""
        for kind, name, line, path in db.execute(observations_sql, tuple(edge)):
            record = db.execute(f"SELECT * FROM {identifier('raw_' + name)} WHERE _line=?", (line,)).fetchone()
            detail = " ".join(f"{k}={record[k]}" for k in (
                "source", "designs", "cfg", "selections", "tier", "reason", "codeword",
                "evidence", "byte", "mask", "value"
            ) if k in record.keys() and record[k])
            print(f"  {kind} {DATA / path}:{line} {detail}".rstrip())
            if name == "q32_vendor_hops":
                for sel in record["selections"].split():
                    cell = db.execute("""SELECT _line,byte,mask FROM raw_pips_full
                        WHERE x=? AND y=? AND mux=? AND sel=?""",
                        (record["cfg_x"], record["cfg_y"], record["cfg"], sel)).fetchone()
                    print(f"    {record['cfg']}[{sel}] byte {cell['byte']} mask {cell['mask']}"
                          f"  {DATA}/chipdb/pips_full.csv:{cell['_line']}")


def coverage(db, package, model):
    for pkg in model["packages"]:
        if package and pkg != package:
            continue
        count = db.execute("SELECT count(*) FROM pins WHERE package=?", (pkg,)).fetchone()[0]
        print(f"{pkg}: {count} mapped pins")
        if pkg == model["qualification"]["package"]:
            q = model["qualification"]
            print(f"  {q['profile']}: {q['pin']} buffer {q['buffer']} up to {q['maximum_input_hz']} Hz")
            print(f"  {DATA / q['record']}")
    print("Fabric-wide observations across packages (no package-specific routing guarantee)")
    for kind, n in db.execute("SELECT kind,n FROM evidence_counts ORDER BY kind"):
        print(f"  {kind}: {n}")


def report(db, args, model):
    if args.command == "inspect":
        inspect_tile(db, args.tile.upper(), model)
    elif args.command == "explain":
        explain(db, args.resource, model, args.limit)
    elif args.command == "coverage":
        coverage(db, args.package, model)
    elif args.command in ("conflicts", "unverified", "uncorroborated"):
        table = args.command
        count = db.execute(f"SELECT count(*) FROM {table}").fetchone()[0]
        print(f"{count} {table}, showing {min(count, args.limit)}")
        for row in db.execute(f"SELECT * FROM {table} ORDER BY src,dst LIMIT ?", (args.limit,)):
            print(f"{row['src']}.{row['dst']}", ", ".join(k for k in row.keys()[2:] if row[k]))
    else:
        files, rows = db.execute("SELECT count(*),sum(rows) FROM sources").fetchone()
        print(f"Validated {files} CSVs, {rows} rows")
        for table in ("documents", "observations", "routing_edges", "conflicts", "uncorroborated", "unverified"):
            print(table, db.execute(f"SELECT count(*) FROM {table}").fetchone()[0])


def main():
    parser = argparse.ArgumentParser(prog="weirdo chipdb", description=__doc__)
    parser.add_argument("--root", type=Path, help="Weirdo source checkout (default: search ancestors)")
    commands = parser.add_subparsers(dest="command", required=True)
    commands.add_parser("validate", help="rebuild and check all source tables")
    commands.add_parser("index", help="create or refresh the local SQLite index")
    commands.add_parser("inspect", help="show wires, pads and routing at a tile").add_argument("tile")
    coverage_parser = commands.add_parser("coverage", help="summarize package and fabric evidence")
    coverage_parser.add_argument("--package", type=str.upper, choices=["Q32", "L48", "L64", "L100"])
    for command, help_text in [
        ("conflicts", "show overlaps between positive evidence and routing exclusions"),
        ("uncorroborated", "show observed edges lacking an independent usage or evidence record"),
        ("unverified", "show vendor edges without silicon witnesses or hard exclusions"),
        ("explain", "trace a wire or SRC.DST to the original observations"),
    ]:
        child = commands.add_parser(command, help=help_text)
        if command == "explain":
            child.add_argument("resource")
        child.add_argument("--limit", type=int, default=10, help="maximum edges to print")
    args = parser.parse_args()
    if getattr(args, "limit", 1) < 1:
        parser.error("--limit must be positive")
    cwd = Path.cwd()
    roots = (args.root.resolve(),) if args.root else (cwd, *cwd.parents)
    root = next((p for p in roots if (p / MODEL / "device.toml").is_file()), None)
    require(root, "run inside a Weirdo source checkout or pass --root PATH")
    db = open_index(root, args.command == "validate")
    try:
        report(db, args, read_toml(root / MODEL / "device.toml"))
        if args.command == "validate":
            audit(db, root)
        if args.command in ("index", "validate"):
            print(root / "target/chipdb/agrv2k.sqlite")
    finally:
        db.close()


if __name__ == "__main__":
    try:
        main()
    except (ValueError, KeyError, TypeError, OSError, csv.Error, sqlite3.Error) as error:
        sys.exit(f"chipdb: {error}")
