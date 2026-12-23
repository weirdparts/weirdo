"""Mutation tests for the AGRV2K research database. No hardware required."""

import contextlib
import hashlib
import io
import sqlite3
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "crates/weirdo/src"))
import chipdb


class ResearchIndex(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.db = sqlite3.connect(":memory:")
        self.addCleanup(self.db.close)
        self.model = chipdb.read_toml(ROOT / chipdb.MODEL / "device.toml")

    def test_rows_preserve_source_line_numbers(self):
        path = self.root / "sample.csv"
        path.write_text('# notes\nx,y,text\n1,2,"one\ntwo"\n\n3,4,last\n')
        self.assertEqual(list(chipdb.read_rows(path, ["x", "y", "text"], self.model)),
                         [(3, "1", "2", "one\ntwo"), (6, "3", "4", "last")])
        for row in ("23,0", "1,-1", "0,14", "0,1,2", "0"):
            path.write_text(f"x,y\n{row}\n")
            with self.assertRaisesRegex(ValueError, "sample.csv:2"):
                list(chipdb.read_rows(path, ["x", "y"], self.model))

    def test_edge_normalization_and_unknown_resources(self):
        self.assertEqual(chipdb.wire("X2Y1_RMUX09", self.model), "X2Y1_RMUX9")
        self.assertEqual(chipdb.wire("X2Y1_alta_ioreg01", self.model), "X2Y1_alta_ioreg01")
        with self.assertRaisesRegex(ValueError, "unknown wire"):
            list(chipdb.checked_edges([("X2Y1_RMUX9", "X0Y1_bad", "vendor", "test", 4)],
                                      {"X2Y1_RMUX9"}))
        with self.assertRaisesRegex(ValueError, "invalid wire"):
            chipdb.wire("X23Y1_RMUX9", self.model)

    def test_distinct_cells_and_clock_assignments(self):
        self.model["bitstream"] = {"cells": ["pips_full"], "clock_bits": ["clock"]}
        self.db.executescript("""
            CREATE TABLE raw_pips_full (_line,x,y,mux,sel,byte,mask);
            INSERT INTO raw_pips_full VALUES (2,'1','2','CFG_RMUX1','3','398','1');
            INSERT INTO raw_pips_full VALUES (3,'1','2','CFG_RMUX1','3','399','2');
            CREATE TABLE raw_clock (_line,source,destination,byte,mask,value);
            CREATE TABLE observations (src,dst,kind,source_table,line);
        """)
        with self.assertRaisesRegex(ValueError, "duplicate or invalid"):
            chipdb.validate_cells(self.db, self.model, set())
        self.db.execute("UPDATE raw_pips_full SET sel='4',byte='398',mask='1' WHERE _line=3")
        with self.assertRaisesRegex(ValueError, "already assigned at line 2"):
            chipdb.validate_cells(self.db, self.model, set())
        self.db.execute("DELETE FROM raw_pips_full WHERE _line=3")
        self.db.executemany("INSERT INTO raw_clock VALUES (?,?,?,?,?,?)", [
            (2, "X1Y1_RMUX1", "X1Y1_IMUX2", "100", "2", "0"),
            (3, "X1Y1_RMUX1", "X1Y1_IMUX2", "100", "2", "1"),
        ])
        with self.assertRaisesRegex(ValueError, "duplicate clock bit"):
            chipdb.validate_cells(self.db, self.model, {"X1Y1_RMUX1", "X1Y1_IMUX2"})
        for byte, mask in [(0, 3), (0, 256), (-1, 1), (99932, 1)]:
            with self.assertRaises(ValueError):
                chipdb.bit(byte, mask, self.model)

    def test_hop_requires_both_selector_cells(self):
        self.db.executescript("""
            CREATE TABLE raw_q32_vendor_hops (_line,pip,cfg_x,cfg_y,cfg,selections);
            INSERT INTO raw_q32_vendor_hops VALUES
                (2,'X10Y1_OMUX00.X11Y1_RMUX18','11','1','CFG_RMUX3','0 7');
        """)
        cells = {(11, 1, "CFG_RMUX3", 0): (91174, 2)}
        with self.assertRaisesRegex(ValueError, "unknown pips_full selector"):
            list(chipdb.hop_observations(self.db, self.model, cells))
        cells[11, 1, "CFG_RMUX3", 7] = (91174, 32)
        self.assertEqual(list(chipdb.hop_observations(self.db, self.model, cells)),
                         [("X10Y1_OMUX0", "X11Y1_RMUX18", 2)])

    def test_matching_count_cannot_hide_a_changed_edge(self):
        model = self.root / chipdb.MODEL
        model.mkdir(parents=True)
        digest = hashlib.sha256(b"a.b\n").hexdigest()
        (model / "evidence.toml").write_text(
            f'[review]\nconflicts = "{digest}"\nuncorroborated = "{digest}"\n')
        self.db.executescript("""
            CREATE TABLE conflicts(src,dst);
            INSERT INTO conflicts VALUES ('a','b');
            CREATE TABLE uncorroborated AS SELECT * FROM conflicts;
        """)
        chipdb.audit(self.db, self.root)
        self.db.execute("UPDATE conflicts SET dst='c'")
        with self.assertRaisesRegex(ValueError, "conflicts changed"):
            chipdb.audit(self.db, self.root)

    def test_freshness_and_failed_import_preserve_old_index(self):
        data = self.root / chipdb.DATA
        data.mkdir(parents=True)
        table = data / "example.csv"
        table.write_text("x\n1\n")
        with patch.object(chipdb, "populate") as populate, contextlib.redirect_stderr(io.StringIO()):
            chipdb.open_index(self.root, False).close()
            chipdb.open_index(self.root, False).close()
            self.assertEqual(populate.call_count, 1)
            table.write_text("x\n2\n")
            populate.side_effect = ValueError("failed")
            with self.assertRaisesRegex(ValueError, "failed"):
                chipdb.open_index(self.root, False)
            table.write_text("x\n1\n")
            chipdb.open_index(self.root, False).close()
            self.assertEqual(populate.call_count, 2)


if __name__ == "__main__":
    unittest.main()
