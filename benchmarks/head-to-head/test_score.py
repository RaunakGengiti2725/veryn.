"""python3 -I test_score.py    Tests of score.py and sheet.py. All outputs of Archify are made up (fakes.py). samples/veryn-shop.json is a
real report of veryn on the made-up repository, samples/veryn-cut.json one with the time limit 0, and samples/veryn-graph-cut.json one on
another made-up repository in which only the graph met its time limit. No tool and no model runs."""
import contextlib, io, json, shutil, sys, tempfile, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path.insert(0, str(HERE))
import fakes, make_pilot, readers, run, score, sheet, truth  # noqa: E402
from fetch_prs import Stop  # noqa: E402

BOX = Path(tempfile.mkdtemp(prefix="score-")).resolve()
with contextlib.redirect_stdout(io.StringIO()): make_pilot.main([str(BOX / "pilot")]); truth.pilot(BOX / "pilot", BOX / "known")
TRUTH = json.loads((BOX / "pilot/TRUTH.json").read_text())["repositories"]
REPORT, CUT, GRAPH_CUT = (json.loads((HERE / f"samples/veryn-{n}.json").read_text()) for n in ("shop", "cut", "graph-cut"))


def quiet(function, *args, **more):
    with contextlib.redirect_stdout(io.StringIO()): return function(*args, **more)


def side(imports=(), disputed=(), beside=(), files=("a", "b", "c", "bad", "odd"), read=("a", "b", "c", "bad"), errors=("bad",), changed=("c",), graph=()):
    return {"imports": list(imports), "disputed": list(disputed), "beside": list(beside), "files": list(files), "read": list(read), "errors": list(errors), "changed": list(changed), "graph": [list(g) for g in graph]}


def shown(*rows, unknown=(), unread=()):
    return {**score.NOTHING, "imports": [{"side": "head", "from": a, "to": b, "line": line, "kind": "import"} for a, b, line in rows], "unknown": [{"side": s, "path": p, "line": l, "reason": "x"} for s, p, l in unknown], "unread": [{"side": s, "path": p, "reason": "x"} for s, p in unread]}


class Words(unittest.TestCase):
    """Each word of the rules, on one pair of files."""
    def word(self, there, out): return [(r[3], r[4]) for r in score.verdicts({"sides": {"base": side(), "head": there}}, out)]

    def test_an_import_that_exists(self):
        there = side([["a", "c", [[2, 4], [9, 9]]]])
        for line, word in ((2, "right"), (4, "right"), (9, "right"), (1, "wrong line"), (5, "wrong line"), (None, "right, no line")):
            with self.subTest(line): self.assertEqual(self.word(there, shown(("a", "c", line))), [(word, True)])
        self.assertEqual(self.word(there, shown()), [("missing, silent", False)])
        for more, word in (({"unknown": [("head", "a", 3)]}, "missing, listed"), ({"unknown": [("head", "a", 9)]}, "missing, listed"), ({"unread": [("head", "a")]}, "missing, listed"), ({"unknown": [("head", "a", 5)]}, "missing, silent"), ({"unknown": [("head", "b", 3)]}, "missing, silent"), ({"unknown": [("base", "a", 3)]}, "missing, silent"), ({"unread": [("base", "a")]}, "missing, silent"), ({"unread": [("head", "c")]}, "missing, silent")):
            with self.subTest(str(more)): self.assertEqual(self.word(there, shown(**more)), [(word, False)])

    def test_a_file_that_fits_a_pattern_that_the_tool_prints_is_listed(self):
        there = side([["dist/a", "c", [[1, 1]]], ["b", "c", [[1, 1]]]], files=("dist/a", "b", "c"), read=("dist/a", "b", "c"), errors=()); self.assertEqual(self.word(there, shown()), [("missing, silent", False)] * 2)
        self.assertEqual(self.word(there, {**shown(), "left_out": ["**/dist/**"]}), [("missing, silent", False), ("missing, listed", False)])

    def test_an_import_that_does_not_exist(self):
        self.assertEqual(self.word(side(), shown(("a", "c", 1))), [("wrong", True)]); self.assertEqual(self.word(side(), shown(("invented", "c", 1))), [("wrong", True)])
        self.assertEqual(self.word(side(), shown(("a", "c", None))), [("wrong", True)]); self.assertEqual(self.word(side([["b", "c", [[1, 1]]]]), shown(("a", "c", 1), ("b", "c", 1))), [("wrong", True), ("right", True)])

    def test_what_nobody_can_judge(self):
        self.assertEqual(self.word(side(), shown(("odd", "c", 1))), [("not judged", True)]); self.assertEqual(self.word(side(), shown(("bad", "c", 1))), [("not judged", True)])
        self.assertEqual(self.word(side([["bad", "c", [[1, 1]]]]), shown()), [("not judged", False)]); there = side(disputed=[["a", "c", [[1, "./c", "c", None]]]]); self.assertEqual(self.word(there, shown(("a", "c", 1))), [("not judged", True)]); self.assertEqual(self.word(there, shown()), [("not judged", False)])

    def test_a_use_without_an_import_is_neither_right_nor_wrong_nor_missing(self):
        there = side(beside=[["a", "c", [3], ["same package"]], ["odd", "c", [3], ["package file on the way"]]]); self.assertEqual(self.word(there, shown(("a", "c", 3), ("odd", "c", 1))), [("beside", True), ("beside", True)]); self.assertEqual(self.word(there, shown()), [])

    def test_the_count(self):
        rows = score.verdicts({"sides": {"base": side(), "head": side([["a", "c", [[2, 2]]], ["b", "c", [[1, 1]]]])}}, shown(("a", "c", 2), ("c", "c2", 1))); got = score.tally(rows)
        self.assertEqual({k: v for k, v in got.items() if v}, {"exist": 2, "right": 1, "missing, silent": 1, "wrong": 1}); self.assertEqual(set(got), {"exist", *score.WORDS}); self.assertEqual(set(score.EXISTS) - set(score.WORDS), set())
        for line, word in ((7, "wrong line"), (None, "right, no line"), (2, "right")): self.assertEqual({k: v for k, v in score.tally(score.verdicts({"sides": {"base": side(), "head": side([["a", "c", [[2, 2]]]])}}, shown(("a", "c", line)))).items() if v}, {"exist": 1, word: 1})

    def test_the_same_rows_get_the_same_words_whichever_tool_shows_them(self):
        """The imports of the real report are written once more in the form of the other tool."""
        known = truth.load(BOX / "known", "shop"); report = json.loads(json.dumps(REPORT)); edges = []
        for e in report["graph"]["edges"]: edges += [{**e, "side": s} for s in ("base", "head")] if e["side"] == "both" else [e]
        report["graph"].update(edges=edges, unknown=[]); report["guard"] = []; fakes.save(BOX / "swap/report.json", report); mine = readers.veryn(BOX / "swap/report.json", TRUTH["shop"]["changed"])
        for language, ends in fakes.ENDS.items():
            top = BOX / "swap" / language; fakes.analysis(top, TRUTH["shop"], language)
            for s, where in (("head", top / "analysis"), ("base", top / "analysis/base")):
                raw = json.loads((where / "raw-facts.json").read_text())
                raw["imports"] = [{"from": r["from"], "to": r["to"], "specifier": "x", "kind": "static", "line": r["line"], "resolved": True, **({"implicit": True} if r["kind"] == "passage" else {})} for r in mine["imports"] + mine["further"] if r["side"] == s and r["from"].endswith(ends)]; fakes.save(where / "raw-facts.json", raw)
        other = readers.archify_analysis([BOX / "swap" / l for l in fakes.ENDS], TRUTH["shop"]["changed"]); one, two = (score.verdicts(known, x) for x in (mine, other)); self.assertGreater(len(one), 20); self.assertEqual(one, two)


class Folder(unittest.TestCase):
    """A folder as run.py leaves it, written by hand."""
    def setUp(self): self.out = Path(tempfile.mkdtemp(prefix="runs-", dir=BOX))

    def plan(self, runs=2, names=("shop", "wide"), arms=("A0", "V0", "A1", "V1")):
        prs = [{"id": n, "folder": n, "base": TRUTH[n]["base"], "head": TRUTH[n]["head"], "paths": TRUTH[n]["changed"], "languages": ["ts"]} for n in names]
        run.save(self.out / "PLAN.json", {"scored": False, "approved_by": "a test", "amendment_commit": "a" * 40, "settings": {"archify": {"version": "3.4.0", "commit": "b" * 40}, "veryn": {"commit": "c" * 40}, "veryn_version": "veryn made up", "claude": {"version": "1", "model": "m", "effort": "high"}},
                                          "machine": {"os": "o", "arch": "a"}, "frozen": {"truth": run.digest(BOX / "known/SHA256.txt")}, "prs": prs, "cells": [{"pr": n, "arm": a, "run": r} for n in names for r in range(1, runs + 1) for a in arms]})

    def did(self, pr, arm, n, outcome="ok", attempt=1, seconds=1.0, answer="", tokens=5, **more):
        folder = self.out / "runs" / pr / arm / f"{n}-{attempt}"; (folder / "desk/out").mkdir(parents=True); use = {"session": {"answer": answer, "cost_usd": 1, "turns": 2, "model": "m", "tokens": dict.fromkeys(run.FIELDS, tokens)}} if arm in ("A1", "V1") else {}
        run.save(folder / "record.json", {"pr": pr, "arm": arm, "run": n, "attempt": attempt, "outcome": outcome, "reason": "" if outcome == "ok" else "why", "seconds": seconds, "parts": [{"language": l, "outcome": "ok"} for l in ("ts", "py")], **use, **more}); return folder / "desk/out"

    def analysis(self, pr, n, **more):
        out = self.did(pr, "A0", n, **{k: more.pop(k) for k in ("seconds", "attempt") if k in more})
        for l in ("ts", "py"): fakes.analysis(out / l, TRUTH[pr], l, **more)

    def report(self, pr, n, page="map", change=None, **more):
        out = self.did(pr, "V0", n, **more); doc = json.loads(json.dumps(REPORT)) if pr == "shop" else {**REPORT, "graph": {"nodes": [], "edges": [], "unknown": [], "counts": {}}}
        if change: change(doc)
        fakes.save(out / "report.json", doc); (out / "map.html").write_text(page)

    def pack(self, pr, n, arrows=(("one", "two"),), **more):
        out = self.did(pr, "A1", n, **more); boxes = [fakes.box("one", "src/cart.ts"), fakes.box("two", "src/price.ts"), fakes.box("new one", "src/cart.ts"), fakes.box("no file")]
        fakes.pack(out / "pack", {"v": fakes.architecture([{"from": a.replace(" ", "-"), "to": b.replace(" ", "-"), "label": "uses"} for a, b in arrows], boxes)})

    def map(self, pr, n, page="map", **more): (self.did(pr, "V1", n, **more) / "map.html").write_text(page)

    def all(self, pr="shop", skip=()):
        for n in (1, 2):
            for arm, make in (("A0", self.analysis), ("V0", self.report), ("A1", self.pack), ("V1", self.map)):
                if (arm, n) not in skip: make(pr, n)

    def collect(self, partial=False): return score.collect(self.out, BOX / "known", partial)[0]
    def cell(self, arm, pr="shop", **more): return self.collect(**more)["cells"][pr][arm]


class Runs(Folder):
    def test_both_tools_on_the_made_up_change(self):
        self.plan(names=("shop",)); self.all(); doc = self.collect(); a, v = (doc["cells"]["shop"][x] for x in ("A0", "V0")); self.assertTrue(doc["complete"]); self.assertEqual((a["count"]["exist"], a["count"]["right"], v["count"]["exist"]), ([24, 24, 24], [24, 24, 24], [24, 24, 24]))
        self.assertEqual({k: m[0] for k, m in v["count"].items() if m[0]}, {"exist": 24, "right": 12, "right, no line": 10, "missing, listed": 2, "beside": 4}); self.assertEqual({k: m[0] for k, m in a["count"].items() if m[0]}, {"exist": 24, "right": 24, "beside": 4})
        self.assertEqual((a["same"], v["same"], v["two_steps"], a["ends"]), (True, True, [2, 2], {"ok": 2})); self.assertEqual(doc["total"]["A0"], a["count"]); self.assertEqual(a["changed"], [10, 10, 10, 10])  # a renamed file has two names
        self.assertEqual((a["importers"], v["importers"][3]), ([10, 10, 10, 10], 10))

    def test_a_run_that_the_tool_did_not_finish_found_nothing(self):
        self.plan(names=("shop",)); self.all(skip=(("A0", 2), ("V0", 2)))
        self.did("shop", "A0", 2, "timeout", seconds=1200); (self.did("shop", "V0", 2, seconds=9) / "report.json").write_text(""); doc = self.collect(); a, v = (doc["cells"]["shop"][x] for x in ("A0", "V0"))
        self.assertEqual((a["count"]["right"], a["count"]["missing, silent"], a["ends"]), ([12, 0, 24], [12, 0, 24], {"ok": 1, "timeout": 1})); self.assertEqual((v["ends"], v["count"]["missing, silent"], v["changed"][:3], v["seconds"]), ({"ok": 1, "no output": 1}, [12, 0, 24], [5, 0, 10], [1.0, 1.0, 1.0])); self.assertIsNone(v["same"]); self.assertEqual(a["seconds"], [1.0, 1.0, 1.0])

    def test_a_run_that_veryn_cut_short_counts_as_it_is(self):
        """One run ended before the first file was read, the other one after all imports were."""
        self.plan(names=("shop",)); self.all(skip=(("V0", 1), ("V0", 2))); fakes.save(self.did("shop", "V0", 1, seconds=17) / "report.json", CUT); self.report("shop", 2, seconds=18, change=lambda doc: doc.update(timeout_stage="rpc", clean=False)); doc = self.collect(); cell = doc["cells"]["shop"]["V0"]
        self.assertEqual((cell["ends"], cell["seconds"], cell["same"], cell["two_steps"], cell["changed"][:3]), ({"cut short": 2}, None, None, None, [5, 0, 10])); self.assertEqual([cell["count"][k] for k in ("exist", "right", "missing, silent")], [[24, 24, 24], [6, 0, 12], [12, 0, 24]])
        self.assertEqual((doc["complete"], doc["both_ran"], doc["total"]["V0"]), (True, ["shop"], cell["count"])); page = score.page(doc)
        for words in ("2 cut short", "stopped its own work: time limit during rpc; stopped its own work: time limit during snapshot", "0 of 2"): self.assertIn(words, page)

    def test_a_graph_that_met_its_time_limit_is_cut_short_too(self):
        """No stage is named then. One file with the reason limit is enough if the run took as long as the graph may take, and never in a faster run."""
        gap = lambda reason: lambda doc: doc["graph"]["unknown"].append({"path": "src/deep.ts", "line": 1, "reason": reason, "side": "both"})
        for reason, seconds, ends in (("limit", 16.75, {"ok": 1, "cut short": 1}), ("limit", 16.749, {"ok": 2}), ("too_large", 18, {"ok": 2})):
            with self.subTest(f"{reason} {seconds}"):
                self.setUp(); self.plan(names=("shop",)); self.all(skip=(("V0", 2),)); self.report("shop", 2, seconds=seconds, change=gap(reason)); cell = self.cell("V0"); self.assertEqual((cell["ends"], cell["count"]["right"]), (ends, [12, 12, 12]))
                self.assertEqual((cell["reasons"], cell["seconds"]), ([], [(1 + seconds) / 2, 1, seconds]) if "cut short" not in ends else (["stopped its own work: time limit during the graph, files with the reason limit: 1, seconds of the run: 16.75"], [1, 1, 1]))
        self.setUp(); self.plan(names=("shop",)); self.all(skip=(("V0", 1), ("V0", 2)))
        for n, seconds in ((1, 17.25), (2, 1.5)): fakes.save(self.did("shop", "V0", n, seconds=seconds) / "report.json", GRAPH_CUT)
        self.assertEqual(self.cell("V0")["ends"], {"cut short": 1, "ok": 1})

    def test_our_own_faults_are_no_result_of_the_tool(self):
        for outcome, make in (("missing", lambda: None), ("missing", lambda: self.did("shop", "V0", 2, "refused")), ("void", lambda: [self.did("shop", "V0", 2, "void", n) for n in (1, 2, 3)]), ("unreadable", lambda: (self.did("shop", "V0", 2) / "report.json").write_text('{"schema": "another"}'))):
            with self.subTest(outcome):
                self.setUp(); self.plan(names=("shop",)); self.all(skip=(("V0", 2),)); make()
                with self.assertRaises(Stop) as stop: self.collect()
                self.assertIn(f"1 of 8 runs have no result, the first is shop V0 run 2: {outcome}", str(stop.exception)); doc = self.collect(partial=True); cell = doc["cells"]["shop"]["V0"]
                self.assertFalse(doc["complete"]); self.assertEqual((cell["ends"], cell["count"]["exist"], cell["count"]["missing, silent"]), ({"ok": 1, outcome: 1}, [24, 24, 24], [0, 0, 0])); self.assertIn("NOT COMPLETE", score.page(doc))

    def test_the_first_pair_can_be_scored_while_the_second_one_is_missing(self):
        late = [(a, n) for a in ("A1", "V1") for n in (1, 2)]; self.plan(names=("shop",)); self.all(skip=late); first = lambda: score.collect(self.out, BOX / "known", first_pair=True)[0]
        with self.assertRaises(Stop) as stop: self.collect()
        self.assertIn("4 of 8 runs have no result", str(stop.exception)); doc = first(); self.assertEqual((doc["complete"], list(doc["cells"]["shop"]), len(doc["runs"]), doc["total"]["V0"]["exist"]), (True, ["A0", "V0"], 4, [24, 24, 24]))
        note = "Only A0 and V0 are on this page"; self.assertIn(note, score.page(doc)); self.assertNotIn("NOT COMPLETE", score.page(doc)); self.pack("shop", 1); self.pack("shop", 2); self.map("shop", 1); self.map("shop", 2); self.assertNotIn(note, score.page(self.collect()))
        (self.out / "runs/shop/A0/2-1").rename(self.out / "gone")
        with self.assertRaises(Stop) as stop: first()
        self.assertIn("1 of 4 runs have no result, the first is shop A0 run 2", str(stop.exception))

    def test_the_last_attempt_counts(self):
        self.plan(names=("shop",)); self.all(skip=(("A0", 1),)); self.did("shop", "A0", 1, "refused"); self.did("shop", "A0", 1, "void", 2); self.analysis("shop", 1, attempt=3); r = next(r for r in self.collect()["runs"] if r["arm"] == "A0"); self.assertEqual((r["attempts"], r["outcome"]), (["refused", "void", "ok"], "ok"))

    def test_a_total_has_only_what_both_tools_ran(self):
        self.plan(runs=1, arms=("A0", "V0")); self.analysis("shop", 1); self.report("shop", 1); self.did("wide", "A0", 1, "not-run"); self.report("wide", 1); doc = self.collect(); self.assertEqual(doc["both_ran"], ["shop"]); self.assertEqual((doc["total"]["V0"]["exist"][0], doc["cells"]["wide"]["V0"]["count"]["exist"][0], doc["cells"]["wide"]["A0"]["count"]), (24, 80, None))
        page = score.page(doc); self.assertIn("| wide | Archify Code Analysis | not run |", page); self.assertIn("only the 1 pull requests", page)

    def test_the_total_adds_pull_requests_of_the_same_run(self):
        self.plan(arms=("A0", "V0"))
        for pr in ("shop", "wide"):
            for n in (1, 2): self.analysis(pr, n, **({"drop": [("head", "src/cart.ts", "src/price.ts")]} if (pr, n) == ("shop", 2) else {})); self.report(pr, n)
        doc = self.collect(); self.assertEqual((doc["total"]["A0"]["exist"], doc["total"]["A0"]["right"], doc["total"]["A0"]["missing, silent"]), ([104, 104, 104], [103.5, 103, 104], [.5, 0, 1])); self.assertEqual(doc["cells"]["shop"]["A0"]["same"], False)
        (self.out / "runs/wide/A0/2-1").rename(self.out / "gone"); doc = self.collect(partial=True); self.assertEqual(doc["total"]["A0"]["right"], [104, 104, 104]); self.assertEqual(doc["total"]["V0"]["exist"], [104, 104, 104])

    def test_the_words_on_an_arrow_do_not_matter_but_its_files_do(self):
        self.plan(names=("shop",)); self.all(skip=(("A1", 1), ("A1", 2))); self.pack("shop", 1, [("one", "two"), ("one", "no file")]); self.pack("shop", 2, [("new one", "two"), ("two", "one")]); self.assertEqual(self.cell("A1")["same"], {"every": 1, "any": 2, "no_file": 1}); self.assertIn("1 of 2 arrows in every run, 1 without a file not compared", score.page(self.collect()))

    def test_files_are_named_in_what_was_saved_or_answered(self):
        self.plan(names=("shop",)); self.all(skip=(("V1", 1), ("V1", 2), ("A1", 1), ("A1", 2)))
        for n in (1, 2): self.map("shop", n, page="<p>src/price.ts &amp; src/cart.ts</p>", answer="see auth.ts"); self.pack("shop", n, answer="look at src/labels.ts")
        cells = self.collect()["cells"]["shop"]; self.assertEqual((cells["V1"]["changed"], cells["V1"]["importers"]), ([1, 1, 1, 10], [1, 1, 1, 10])); self.assertEqual((cells["A1"]["changed"], cells["A1"]["importers"]), ([1, 1, 1, 10], [2, 2, 2, 10]))

    def test_all_text_that_was_saved_is_read_as_a_person_sees_it(self):
        out = self.did("shop", "V1", 1); (out / "deep").mkdir()
        for name, text in (("deep/a.html", "x&amp;y.ts"), ("b.md", "two"), ("c.png", "three"), ("d.JSON", "four")): (out / name).write_text(text)
        self.assertEqual(score.saved(out.parent.parent, "said"), ["said", "two", "four", "x&y.ts"])

    def test_two_runs_differ_when_anything_that_was_read_differs(self):
        for key in ("imports", "further", "unknown", "unread", "changed"):
            with self.subTest(key):
                self.setUp(); self.plan(names=("shop",), arms=("V0",)); self.report("shop", 1)
                def change(doc):
                    graph = doc["graph"]; path = {n["id"]: n["path"] for n in graph["nodes"]}
                    if key in ("imports", "further"): next(e for e in graph["edges"] if e["side"] != "base" and (path[e["to"]] in TRUTH["shop"]["changed"]) == (key == "imports"))["line"] = 99
                    if key == "unknown": graph["unknown"].pop(next(i for i, u in enumerate(graph["unknown"]) if u["reason"] in readers.IMPORT_GAPS))
                    if key == "unread": doc["guard"] = [*doc["guard"], {"side": "head", "path": "src/x.ts", "reason": "y"}]
                    if key == "changed": next(n for n in graph["nodes"] if n["change"] == "modified")["change"] = "added"
                self.report("shop", 2); self.assertTrue(self.cell("V0")["same"]); (self.out / "runs/shop/V0/2-1").rename(self.out / "gone"); self.report("shop", 2, change=change); self.assertFalse(self.cell("V0")["same"])

    def test_the_map_of_the_agent_is_compared_byte_for_byte(self):
        self.plan(names=("shop",)); self.all(); self.assertTrue(self.cell("V1")["same_map_as_V0"]); (self.out / "runs/shop/V1/2-1/desk/out/map.html").write_text("mop"); self.assertFalse(self.cell("V1")["same_map_as_V0"]); self.assertIn("| shop | no, or no map |", score.page(self.collect()))
        (self.out / "runs/shop/V1/2-1/desk/out/map.html").rename(self.out / "gone.html"); self.assertEqual(self.cell("V1")["ends"], {"ok": 1, "no output": 1})

    def test_the_median_and_the_range(self):
        self.assertEqual(score.middle([9, 1, 2, None]), [2, 1, 9]); self.assertIsNone(score.middle([])); self.assertEqual([score.spread(m) for m in ([2, 2, 2], [1.5, 1, 2], None)], ["2", "1.5 (1 to 2)", "not run"]); self.assertEqual(score.number(1234567), "1,234,567")

    def test_a_language_without_a_judge_gets_no_share_of_importers(self):
        known = truth.load(BOX / "known", "shop"); pr = {"paths": ["a.go"]}; self.assertIsNone(score.named({"a.go"}, pr, known)["importers"]); self.assertEqual(score.named({"a.go"}, pr, known)["changed"], [1, 1])

    def test_other_commits_are_refused(self):
        self.plan(names=("shop",)); self.all(); plan = json.loads((self.out / "PLAN.json").read_text()); plan["prs"][0]["head"] = "f" * 40; run.save(self.out / "PLAN.json", plan)
        with self.assertRaises(Stop) as stop: self.collect()
        self.assertIn("other commits", str(stop.exception))

    def test_another_truth_is_refused(self):
        self.plan(names=("shop",)); self.all(); other = self.out / "known"; shutil.copytree(BOX / "known", other); self.assertTrue(score.collect(self.out, other)[0]["complete"])  # the same files in another place are the same truth
        wide = other / "wide.json"; wide.write_text(wide.read_text() + "\n"); truth.seal(other)
        with self.assertRaises(Stop) as stop: score.collect(self.out, other)
        self.assertIn("is not the truth that was written before these runs", str(stop.exception))

    def test_what_is_not_judged_is_listed_with_every_answer(self):
        self.plan(names=("shop",)); self.all(); doc, known = score.collect(self.out, BOX / "known"); self.assertEqual(len(score.not_judged(doc, known)), 1); t = known["shop"]["sides"]["head"]
        row = next(i for i in t["imports"] if i[0] == "src/cart.ts"); t["imports"].remove(row); t["disputed"].append(["src/cart.ts", "src/price.ts", [[1, "./price", "src/price.ts", None]]]); t["errors"].append("src/half.ts"); other = {"shop": known["shop"]}
        for r in doc["runs"]:
            if "rows" in r: shown = readers.veryn(self.out / f"runs/shop/V0/{r['run']}-1/desk/out/report.json", TRUTH["shop"]["changed"]) if r["arm"] == "V0" else readers.archify_analysis([self.out / f"runs/shop/A0/{r['run']}-1/desk/out" / l for l in ("ts", "py")], TRUTH["shop"]["changed"]); r["rows"] = score.verdicts(known["shop"], shown)
        self.assertEqual(score.not_judged(doc, other)[1:], [["shop", "head", "src/cart.ts", "src/price.ts", "line 1 ./price: src/price.ts or nothing", "line 1", "line 1"], ["shop", "head", "src/half.ts", "src/price.ts", "syntax error in the importing file", "line 1", "nothing"]])

    def test_the_command_writes_three_files_once(self):
        self.plan(names=("shop",)); self.all(); out = self.out / "results"; quiet(score.main, [str(self.out), str(BOX / "known"), str(out)]); self.assertEqual(sorted(p.name for p in out.iterdir()), ["NOT-JUDGED.tsv", "RESULTS.json", "RESULTS.md"]); page = (out / "RESULTS.md").read_text(); self.assertIn("PILOT", page); self.assertNotIn("NOT COMPLETE", page)
        lines = page.splitlines(); self.assertEqual([len(set(l.count(" | ") for l in block)) for block in ([l for l in part.splitlines() if l.startswith("| ")] for part in page.split("## ")[1:]) if block], [1] * 6); self.assertTrue(any(l.startswith("| **total** | veryn |") for l in lines)); self.assertIn("not judged", next(l for l in lines if l.startswith("| Pull request | Tool | exist")))
        with self.assertRaises(Stop): quiet(score.main, [str(self.out), str(BOX / "known"), str(out)])


class Sheet(Folder):
    def rated(self, arrows=12):
        """Results with one picture of twelve boxes. Only some of them are joined in the code."""
        self.plan(runs=1, names=("wide",)); names = [f"src/part{n:02}.ts" for n in range(1, 41)]; boxes = [fakes.box(f"box {n}", names[n]) for n in range(arrows + 1)]
        self.analysis("wide", 1); self.report("wide", 1); self.map("wide", 1); fakes.pack(self.did("wide", "A1", 1) / "pack", {"v": fakes.architecture([{"from": f"box-{n}", "to": f"box-{n + 1}", "label": f"says {n}", "citations": [{"path": names[n], "line": 1, "end_line": 2}]} for n in range(arrows)], boxes)})
        quiet(score.main, [str(self.out), str(BOX / "known"), str(self.out / "results")]); quiet(sheet.make, self.out / "results/RESULTS.json", BOX / "known", self.out / "sheet"); return json.loads((self.out / "sheet/KEY.json").read_text())["rows"]

    def fill(self, name, word):
        """word(number, row of the key) gives the four last cells."""
        rows = json.loads((self.out / "sheet/KEY.json").read_text())["rows"]; lines = (self.out / "sheet/SHEET.tsv").read_text().splitlines(); done = [lines[0]] + ["\t".join([*l.split("\t")[:len(sheet.GIVEN)], *word(n, r)]) for n, (l, r) in enumerate(zip(lines[1:], rows), 1)]
        (self.out / name).write_text("\n".join(done) + "\n"); return name.split(".")[0], self.out / name

    def test_one_row_in_ten_is_made_up_and_nothing_on_the_sheet_says_so(self):
        rows = self.rated(14); fake = [r for r in rows if r["made_up"]]; self.assertEqual((len(rows), len(fake)), (16, 2)); text = (self.out / "sheet/SHEET.tsv").read_text(); self.assertNotIn("made", text); self.assertNotIn("like ", text)
        real = {(tuple(r["from_files"]), tuple(r["to_files"])) for r in rows if not r["made_up"]}; words = {r["relation"] for r in rows if not r["made_up"]}
        for f in fake: pair = (tuple(f["from_files"]), tuple(f["to_files"])); self.assertNotIn(pair, real); self.assertNotIn(pair[::-1], real); self.assertIn(f["relation"], words); self.assertTrue(f["cites"])
        self.assertNotEqual([r["id"] for r in rows if not r["made_up"]], [f"a{n}" for n in range(1, 15)]); again = Path(tempfile.mkdtemp(dir=BOX)) / "x"; quiet(sheet.make, self.out / "results/RESULTS.json", BOX / "known", again); self.assertEqual((again / "SHEET.tsv").read_text(), text)

    def test_boxes_that_the_code_joins_are_never_a_made_up_row(self):
        known = {"sides": {"base": side(files="abcdef", read="abcdef", errors="f", graph=[("a", "b")]), "head": side(files="abcdef", read="abcdef", errors="f", graph=[("b", "c")])}}; boxes = [(n.upper(), (n,)) for n in "acdef"] + [("no file", ())]
        got = {(a[0], b[0]) for a, b in sheet.strangers(known, boxes, {(("d",), ("e",))})}; self.assertEqual(got, {("A", "D"), ("D", "A"), ("A", "E"), ("E", "A"), ("C", "D"), ("D", "C"), ("C", "E"), ("E", "C")})

    def test_the_first_run_that_worked_is_rated_and_no_made_up_row_was_drawn_in_another_one(self):
        self.plan(runs=3, names=("shop",)); self.did("shop", "A1", 1, "timeout"); self.pack("shop", 2, [("one", "two")]); self.pack("shop", 3, [("two", "one")]); seen, real = [], sheet.strangers
        for n in (1, 2, 3): self.analysis("shop", n); self.report("shop", n); self.map("shop", n)
        quiet(score.main, [str(self.out), str(BOX / "known"), str(self.out / "results")]); sheet.strangers = lambda known, boxes, drawn: seen.append((boxes, drawn)) or real(known, boxes, drawn)
        try: rows = quiet(sheet.make, self.out / "results/RESULTS.json", BOX / "known", self.out / "sheet")
        finally: sheet.strangers = real
        cart, price = ("src/cart.ts",), ("src/price.ts",); self.assertEqual([(r["run"], r["from"], r["to"]) for r in rows], [(2, "one", "two")]); self.assertEqual(seen, [([("one", cart), ("two", price)], {(cart, price), (price, cart)})])

    def test_the_result_counts_real_rows_only(self):
        self.rated(18); at = lambda word: [word, "src/part01.ts" if word != "cannot tell" else "", "1" if word != "cannot tell" else "", ""]; seen = []
        one = self.fill("one.tsv", lambda n, r: at("contradicted" if r["made_up"] else "supported")); two = self.fill("two.tsv", lambda n, r: at("supported" if r["made_up"] else (seen.append(n), "contradicted" if len(seen) == 1 else "supported")[1])); three = self.fill("three.tsv", lambda n, r: at("cannot tell"))
        doc = quiet(sheet.result, self.out / "sheet", BOX / "pilot", [one, two]); self.assertEqual((doc["agree"], doc["total"]), ([17, 18], {"supported": 17, "contradicted": 0, "cannot tell": 0, "raters differ": 1})); self.assertEqual(doc["made_up"], {"one": {"supported": 0, "contradicted": 2, "cannot tell": 0}, "two": {"supported": 2, "contradicted": 0, "cannot tell": 0}})
        alone = {"supported": 17, "contradicted": 1, "cannot tell": 0}; self.assertEqual(doc["second_alone"], {"arrows": {"wide": alone}, "total": alone}); page = (self.out / "sheet/RATED.md").read_text(); self.assertIn("by the words of two alone:\n\n| Pull request | Arrows | supported | contradicted | cannot tell |\n", page); self.assertIn("| **total** | 18 | 17 | 1 | 0 |", page)
        doc = quiet(sheet.result, self.out / "sheet", BOX / "pilot", [one, two, three]); self.assertEqual(doc["total"], {"supported": 17, "contradicted": 0, "cannot tell": 1, "raters differ": 0}); self.assertIn("not blind", (self.out / "sheet/RATED.md").read_text())

    def test_kappa(self):
        s, c, t = sheet.WORDS; self.assertEqual(sheet.kappa([s, c], [s, c]), 1); self.assertEqual(sheet.kappa([s, s, c, c], [s, c, s, c]), 0); self.assertAlmostEqual(sheet.kappa([s] * 25 + [c] * 25, [s] * 20 + [c] * 5 + [s] * 10 + [c] * 15), .4); self.assertIsNone(sheet.kappa([s, s], [s, s])); self.assertIsNone(sheet.kappa([], [])); self.assertLess(sheet.kappa([s, t], [t, s]), 0)

    def test_a_sheet_with_a_fault_is_refused(self):
        self.rated(); good = lambda n, r: ["supported", "src/part01.ts", "1", ""]
        for name, word, says in (("empty", lambda n, r: ["", "", "", ""], "row 1 has the word ''"), ("no line", lambda n, r: ["supported", "src/part01.ts", "", ""], "row 1: src/part01.ts: does not exist"), ("late line", lambda n, r: ["contradicted", "src/part01.ts", "2", ""], "src/part01.ts:2 does not exist"), ("zero", lambda n, r: ["supported", "src/part01.ts", "0", ""], "does not exist"), ("no file", lambda n, r: ["supported", "src/none.ts", "1", ""], "src/none.ts:1 does not exist")):
            with self.subTest(name):
                with self.assertRaises(Stop) as stop: quiet(sheet.result, self.out / "sheet", BOX / "pilot", [self.fill("a.tsv", good), self.fill("b.tsv", word)])
                self.assertIn(says, str(stop.exception))
        one, two = self.fill("a.tsv", good), self.fill("b.tsv", good); lines = two[1].read_text().splitlines(); two[1].write_text("\n".join([lines[0], lines[2], lines[1], *lines[3:]]) + "\n")
        for raters, says in (([one, two], "row 1 was moved"), ([one], "two raters")):
            with self.assertRaises(Stop) as stop: quiet(sheet.result, self.out / "sheet", BOX / "pilot", raters)
            self.assertIn(says, str(stop.exception))
        two[1].write_text("\n".join([lines[0], "7" + lines[1][1:], *lines[2:]]) + "\n")  # only the number, everything else fits
        with self.assertRaises(Stop) as stop: quiet(sheet.result, self.out / "sheet", BOX / "pilot", [one, two])
        self.assertIn("row 1 was moved", str(stop.exception)); two[1].write_text("\n".join(lines[:-1]) + "\n")
        with self.assertRaises(Stop): quiet(sheet.result, self.out / "sheet", BOX / "pilot", [one, two])
        two = self.fill("b.tsv", good); quiet(sheet.result, self.out / "sheet", BOX / "pilot", [one, two]); page = self.out / "sheet/SHEET.tsv"; page.write_text(page.read_text() + "\n")
        with self.assertRaises(Stop) as stop: quiet(sheet.result, self.out / "sheet", BOX / "pilot", [one, two])
        self.assertIn("not the sheet that make wrote", str(stop.exception))


if __name__ == "__main__": unittest.main()
