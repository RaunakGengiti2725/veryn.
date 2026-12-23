"""python3 test_readers.py    Offline. samples/veryn-shop.json is a real report on the pilot, all outputs of Archify are made up."""
import copy, json, os, tempfile, unittest
from pathlib import Path

import pathlib, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import fakes, make_pilot, readers  # noqa: E402
from readers import Unreadable

HERE = Path(__file__).resolve().parent
TRUTH = {**make_pilot.truth(make_pilot.SHOP), "base": "a" * 40, "head": "b" * 40}
CHANGED = TRUTH["changed"]
pairs = lambda rows, kind="import": {(r["side"], r["from"], r["to"]) for r in rows if r["kind"] == kind}
CHANGE = {("src/rates.json", None, "modified"), ("api/__init__.py", None, "modified"), ("api/tax.py", None, "modified"), ("src/legacy.ts", None, "removed"), ("src/new-name.ts", "src/old-name.ts", "renamed"),
          ("src/price.ts", None, "modified"), ("src/projects.ts", None, "modified"), ("src/report.ts", None, "modified"), ("src/uses-name.ts", None, "modified")}
WANT = {(r["side"], r["from"], r["to"]) for r in TRUTH["imports"] if r["kind"] == "import" and r["to"] in CHANGED}


class Box(unittest.TestCase):
    def setUp(self):
        box = tempfile.TemporaryDirectory(); self.addCleanup(box.cleanup); self.root = Path(box.name).resolve()

    def refuses(self, words, call, *args, **more):
        with self.assertRaises(Unreadable) as got: call(*args, **more)
        self.assertIn(words, str(got.exception))


class Veryn(Box):
    def setUp(self): super().setUp(); self.doc = json.loads((HERE / "samples" / "veryn-shop.json").read_text())

    def read(self, doc=None):
        path = self.root / "report.json"; path.write_text(json.dumps(doc or self.doc)); return readers.veryn(path, CHANGED)

    def test_a_real_report_has_every_known_import_and_no_other(self):
        # veryn does not read a file with a syntax error. It says so, and it has no arrow for that file.
        got = self.read(); half = {(s, "src/half.ts", "src/price.ts") for s in readers.SIDES}
        self.assertEqual(pairs(got["imports"]), WANT - half); self.assertEqual((len(WANT), len(half & WANT)), (24, 2)); self.assertEqual({(u["side"], u["path"], u["reason"]) for u in got["unread"]}, {(s, "src/half.ts", "parse_error") for s in readers.SIDES})
        self.assertEqual(got["facts"]["two_steps"], TRUTH["two_steps"]["head"]); self.assertEqual(got["facts"]["one_step"], [p for p in TRUTH["one_step"]["base"] if p != "src/half.ts"])
        self.assertEqual({(r["from"], r["to"]) for r in got["further"]}, {("api/routes.py", "api/invoice.py"), ("src/checkout.ts", "src/cart.ts")})
        self.assertEqual(pairs(got["imports"], "passage"), {(s, f, "api/__init__.py") for s in readers.SIDES for f in ("api/invoice.py", "tests/test_tax.py")})
        self.assertEqual(got["facts"]["issues"], [["lost", "src/projects.ts:6:9"]])

    def test_a_renamed_file_has_its_old_path_at_the_base(self):
        rows = {(r["side"], r["to"]) for r in self.read()["imports"] if r["from"] == "src/uses-name.ts"}
        self.assertEqual(rows, {("base", "src/old-name.ts"), ("head", "src/new-name.ts")})
        self.assertEqual({(c["path"], c["old"], c["change"]) for c in self.read()["changed"]}, CHANGE)
        # The importer itself can be the renamed file, and it can hold an import that nobody can follow.
        self.doc["graph"]["edges"].append({"from": "src/new-name.ts", "to": "src/price.ts", "kind": "import", "line": 2, "side": "both"})
        self.doc["graph"]["unknown"].append({"path": "src/new-name.ts", "line": 3, "reason": "dynamic_import", "side": "both"})
        got = self.read(); self.assertTrue({("base", "src/old-name.ts", "src/price.ts"), ("head", "src/new-name.ts", "src/price.ts")} <= pairs(got["imports"]))
        self.assertEqual({(u["side"], u["path"]) for u in got["unknown"] if u["line"] == 3}, {("base", "src/old-name.ts"), ("head", "src/new-name.ts")})

    def test_a_line_is_given_only_for_the_side_it_belongs_to(self):
        lines = {(r["side"], r["from"], r["to"]): r["line"] for r in self.read()["imports"]}
        self.assertEqual((lines["base", "src/labels.ts", "src/price.ts"], lines["head", "src/labels.ts", "src/price.ts"]), (None, 4))
        self.assertEqual(lines["base", "src/report.ts", "src/legacy.ts"], 1)

    def test_what_the_tool_does_not_know_or_did_not_read(self):
        self.doc["graph"]["unknown"].append({"path": "src/big.ts", "line": 1, "reason": "too_large", "side": "head"}); self.doc["guard"].append({"side": "base", "path": "src/link.ts", "reason": "symlink"})
        got = self.read(); self.assertEqual({(u["side"], u["path"], u["reason"]) for u in got["unknown"]},
                                            {("head", "src/broken.ts", "unresolved_import"), ("base", "src/plugins.ts", "dynamic_import"), ("head", "src/plugins.ts", "dynamic_import")})
        self.assertEqual([u for u in got["unread"] if u["path"] != "src/half.ts"], [{"side": "head", "path": "src/big.ts", "reason": "too_large"}, {"side": "base", "path": "src/link.ts", "reason": "symlink"}])

    def test_a_report_that_was_cut_short_says_so(self):
        """samples/veryn-cut.json is what the program wrote about the same change with the time limit 0: no file, and one gap without a path."""
        self.assertIsNone(self.read()["facts"]["cut"]); got = readers.veryn(HERE / "samples" / "veryn-cut.json", CHANGED); self.assertEqual((got["facts"]["cut"], got["imports"], got["changed"]), ("time limit during snapshot", [], []))
        self.assertEqual(got["unread"], [{"side": s, "path": "", "reason": "limit"} for s in readers.SIDES]); self.doc["timeout_stage"] = "rpc"; got = self.read(); self.assertEqual((got["facts"]["cut"], len(pairs(got["imports"]))), ("time limit during rpc", 22))
        del self.doc["timeout_stage"]; self.doc["not_checked"] = {"snapshot": "parse_error", "diff": "parse_error"}; self.assertEqual(self.read()["facts"]["cut"], "nothing was checked, parse_error")
        self.doc["not_checked"] = {"http": "limit"}; self.assertIsNone(self.read()["facts"]["cut"])  # one check of the services less, the imports are whole

    def test_files_with_the_reason_limit_are_counted(self):
        """samples/veryn-graph-cut.json is what a development build wrote about a made-up repository with --budget 1. Only the graph met its limit: it read no
        file, and no stage is named. A single file that the parser gave up on leaves the same reason in a run that is complete."""
        got = readers.veryn(HERE / "samples" / "veryn-graph-cut.json", ["src/a.ts"]); self.assertEqual((got["facts"]["cut"], got["facts"]["limits"], got["facts"]["counts"]["files_scanned"], got["imports"]), (None, 2, 0, []))
        self.assertEqual((self.read()["facts"]["limits"], readers.GRAPH_SECONDS), (0, 16.75)); gaps = self.doc["graph"]["unknown"]; gaps += [{"path": f"src/{r}.ts", "line": 1, "reason": r, "side": "both"} for r in ("too_large", "not_read", "parse_error")]
        self.assertEqual(self.read()["facts"]["limits"], 0); gaps += [{"path": "src/deep.ts", "line": 1, "reason": "limit", "side": s} for s in readers.SIDES]; got = self.read(); self.assertEqual((got["facts"]["limits"], got["facts"]["cut"]), (1, None))

    def test_words_that_are_not_known_are_refused(self):
        for words, change in (("schema", lambda d: d.update(schema="veryn.dossier/1")), ("side of an edge", lambda d: d["graph"]["edges"][0].update(side="left")), ("kind of edge", lambda d: d["graph"]["edges"][0].update(kind="call")),
                              ("change of a file", lambda d: d["graph"]["nodes"][0].update(change="moved")), ("reason of a gap", lambda d: d["graph"]["unknown"][0].update(reason="tired")), ("side of a gap", lambda d: d["graph"]["unknown"][0].update(side="up")),
                              ("side of a guard", lambda d: d["guard"].append({"side": "both", "path": "x", "reason": "y"})), ("without its node", lambda d: d["graph"]["edges"][0].update(to="src/nobody.ts")),
                              ("no graph", lambda d: d.update(graph=None, not_checked={"snapshot": "no base"})), ("KeyError", lambda d: d["graph"].pop("unknown")), ("TypeError", lambda d: d["graph"].update(nodes=None)), ("KeyError", lambda d: d.pop("guard"))):
            doc = copy.deepcopy(self.doc); change(doc)
            with self.subTest(words): self.refuses(words, self.read, doc)
        (self.root / "half.json").write_text('{"schema": '); self.refuses("half.json", readers.veryn, self.root / "half.json", CHANGED); self.refuses("none.json", readers.veryn, self.root / "none.json", CHANGED)


class Analysis(Box):
    def read(self, *languages, **more): return readers.archify_analysis([fakes.analysis(self.root / l, TRUTH, l, **more) for l in languages or ("ts", "py")], CHANGED)

    def test_two_languages_give_every_import_on_both_sides(self):
        got = self.read(); self.assertEqual(pairs(got["imports"]), WANT); self.assertEqual(got["facts"]["languages"], ["ts", "py"])
        self.assertEqual(pairs(got["imports"], "passage"), {(s, f, "api/__init__.py") for s in readers.SIDES for f in ("api/invoice.py", "tests/test_tax.py")})
        self.assertEqual({(r["from"], r["to"]) for r in got["further"]}, {("api/routes.py", "api/invoice.py"), ("src/checkout.ts", "src/cart.ts"), ("src/page.tsx", "src/checkout.ts"), ("src/projects.ts", "src/auth.ts"), ("src/projects.ts", "src/db.ts")})
        self.assertEqual({(u["side"], u["path"], u["line"]) for u in got["unknown"]}, {("head", "src/broken.ts", 1), *((s, f, 1) for s in readers.SIDES for f in ("src/plugins.ts", "src/page.tsx", "api/routes.py"))})
        self.assertEqual(got["facts"]["unresolved"], {"base": {"external": 2, "outside": 0, "unknown": 0, "opaque": 1}, "head": {"external": 2, "outside": 0, "unknown": 1, "opaque": 1}})

    def test_one_language_gives_only_its_own_files(self):
        got = self.read("ts"); self.assertFalse(any(r["from"].endswith(".py") for r in got["imports"])); self.assertNotIn("api/tax.py", got["read"]["head"])
        self.assertEqual({s: {"src/old-name.ts", "src/new-name.ts", "src/legacy.ts", "src/price.ts"} & set(got["read"][s]) for s in readers.SIDES},
                         {"base": {"src/old-name.ts", "src/legacy.ts", "src/price.ts"}, "head": {"src/new-name.ts", "src/price.ts"}})

    def test_each_side_has_its_own_line_and_the_first_one_counts(self):
        more = lambda line, **x: {"from": "src/cart.ts", "to": "src/price.ts", "specifier": "./price", "kind": "require", "line": line, "resolved": True, **x}
        got = self.read("ts", extra=[more(9), more(7)], drop={("head", "src/cart.ts", "src/price.ts")})
        self.assertEqual({r["side"]: r["line"] for r in got["imports"] if r["from"] == "src/cart.ts"}, {"base": 1, "head": 7})

    def test_an_import_counts_before_a_passage_whatever_comes_first(self):
        row = lambda line, **x: {"from": "api/routes.py", "to": "api/tax.py", "specifier": "x", "kind": "static", "line": line, "resolved": True, **x}
        for extra in ([row(1, implicit=True), row(8)], [row(8), row(1, implicit=True)]):
            got = [r for r in self.read("py", extra=extra)["imports"] if r["from"] == "api/routes.py"]
            self.assertEqual([(r["kind"], r["line"]) for r in got], [("import", 8)] * 2)

    def test_a_file_that_imports_itself_is_no_edge(self):
        self.assertFalse([r for r in self.read("ts", extra=[{"from": "src/price.ts", "to": "src/price.ts", "specifier": "x", "kind": "static", "line": 1, "resolved": True}])["imports"] if r["from"] == r["to"]])

    def test_calls_into_the_change_are_counted_for_each_side_and_only_between_files(self):
        calls = [fakes.call("src/cart.ts", 3, "src/price.ts"), fakes.call("src/page.tsx", 2, "src/checkout.ts"), fakes.call("src/price.ts", 3, "src/price.ts"), fakes.call("src/cart.ts", 4)]
        self.assertNotIn("file", calls[2]["target"]); named = {**calls[0], "file": "src/price.ts", "resolution": "python-source-declaration"}  # some forms name their own file
        self.assertEqual(self.read("ts", calls=[*calls, named])["facts"]["calls_into_the_change"], {"base": 1, "head": 1})

    def test_counts_that_the_page_shows(self):
        got = self.read(omitted=3)["facts"]; self.assertEqual((got["importers_counted"]["src/price.ts"], got["importers_counted"]["api/tax.py"], got["omitted_records"]), (7, 2, 6))
        self.assertEqual(self.read("ts", records=[{"kind": "known-users", "path": "src/price.ts"}])["facts"]["changed_definitions_with_callers"], 1)

    def test_the_change_and_the_files_it_skipped(self):
        got = self.read("ts", skipped=[{"path": "src/link.ts", "mode": "120000", "type": "blob", "oid": "0" * 40}])
        self.assertEqual({(c["path"], c["old"], c["change"]) for c in got["changed"]}, CHANGE)
        self.assertEqual(got["unread"], [{"side": "head", "path": "src/link.ts", "reason": "skipped, mode 120000"}])

    def test_a_file_with_a_syntax_error_counts_as_not_read(self):
        """Archify names such a file with a message on the side where it stands, and it may still show some of its imports."""
        got = self.read("ts", broken=[("head", "src/half.ts")]); self.assertEqual(got["unread"], [{"side": "head", "path": "src/half.ts", "reason": "syntax error, line 3: ')' expected."}]); self.assertIn(("head", "src/half.ts", "src/price.ts"), pairs(got["imports"]))
        got = self.read("ts", broken=[(s, "src/half.ts") for s in readers.SIDES], skipped=[{"path": "src/half.ts", "mode": "120000"}]); self.assertEqual([(u["side"], u["reason"]) for u in got["unread"]], [("base", "syntax error, line 3: ')' expected."), ("head", "skipped, mode 120000")])  # one row for each file, the first reason stays

    def test_the_patterns_of_files_that_archify_leaves_out(self):
        got = self.read("ts"); self.assertEqual(got["left_out"], sorted(fakes.LEFT_OUT)); gone = readers.leaves_out(got["left_out"])
        for path, out in (("dist/a.js", True), ("a/dist/b/c.js", True), ("distx/a.js", False), ("a/xdist/b.js", False), ("dist", False), ("types.d.ts", True), ("a/b/types.d.ts", True), ("a/xd.ts", False), ("a/b.d.tsx", False), ("venv-1/a.py", True), ("a/venv-x/b.py", True), ("venv/a.py", False),
                          ("target/a/B.java", True), ("x/target/B.java", True), ("target/a/b.ts", False), ("src/cart.ts", False)):
            with self.subTest(path): self.assertEqual(gone(path), out)
        one = readers.leaves_out(["src/*.ts"]); self.assertEqual([one(p) for p in ("src/a.ts", "src/b/a.ts", "a.ts")], [True, False, False]); self.assertFalse(readers.leaves_out([])("a.ts"))
        for odd in ("a?.ts", "{a,b}.ts", "b}.ts", "a\\b"):
            with self.subTest(odd): self.refuses("a pattern of a kind", readers.leaves_out, [odd])

    def test_a_use_of_a_java_type_is_a_row_like_an_import(self):
        """Archify writes both in the same way. Which of the two it is, only the truth says."""
        clinic = {**make_pilot.truth(make_pilot.CLINIC), "base": "a" * 40, "head": "b" * 40}; got = readers.archify_analysis([fakes.analysis(self.root / "java", clinic, "java")], clinic["changed"]); want = [r for r in clinic["imports"] if r["to"] in clinic["changed"]]
        self.assertEqual([sum(r["side"] == s and (r["kind"] == "import") is named for r in want) for s in readers.SIDES for named in (True, False)], [5, 4, 4, 4]); self.assertEqual(pairs(got["imports"]), {(r["side"], r["from"], r["to"]) for r in want})
        self.assertEqual({(r["from"].rsplit("/", 1)[1], r["to"].rsplit("/", 1)[1]) for r in got["further"]}, {("Start.java", "PetPage.java")})

    def test_words_that_are_not_known_are_refused(self):
        def broken(words, name, change):
            with self.subTest(words):
                home = fakes.analysis(self.root / "bad", TRUTH, "ts"); path = home / "analysis" / name; doc = json.loads(path.read_text()); change(doc); path.write_text(json.dumps(doc)); self.refuses(words, readers.archify_analysis, [home], CHANGED)
        broken("version of the facts", "raw-facts.json", lambda d: d.update(schema_version=2)); broken("kind of import", "base/raw-facts.json", lambda d: d["imports"][0].update(kind="guess"))
        broken("KeyError", "raw-facts.json", lambda d: d["imports"][0].pop("line")); broken("KeyError", "raw-facts.json", lambda d: d["imports"][0].pop("to"))
        broken("status of a changed file", "view-context.json", lambda d: d["run"]["pullRequest"]["changedFiles"][0].update(status="copied")); broken("does not compare", "view-context.json", lambda d: d["run"].pop("pullRequest"))
        (self.root / "bad/analysis/base/raw-facts.json").unlink(); fakes.save(self.root / "bad/analysis/view-context.json", json.loads((fakes.analysis(self.root / "ok", TRUTH, "ts") / "analysis/view-context.json").read_text()))
        self.refuses("raw-facts.json", readers.archify_analysis, [self.root / "bad"], CHANGED)


class Pack(Box):
    boxes = [fakes.box("Cart", "src/cart.ts"), fakes.box("Price", "src/price.ts", change="modified"), fakes.box("Legacy", "src/legacy.ts", change="removed")]
    arrows = [{"from": "cart", "to": "price", "label": "asks for", "citations": [{"path": "src/cart.ts", "line": 1, "end_line": 3}]}, {"from": "cart", "to": "legacy", "change": "removed", "citations": [{"path": "src/cart.ts", "line": 9}]}]
    steps = {"diagram_type": "sequence", "participants": [fakes.box("Cart"), fakes.box("Price")], "messages": [{"from": "cart", "to": "price", "label": "price(1)"}]}

    def read(self, views=None, home="out", **more): fakes.pack(self.root / home, views or {"overview": fakes.architecture(self.arrows, self.boxes)}); return readers.archify_pack(self.root / "out", CHANGED, **more)

    def test_boxes_arrows_and_their_sources(self):
        got = self.read(); self.assertEqual([(n["id"], n["files"], n["change"]) for n in got["nodes"]], [("overview/cart", ["src/cart.ts"], None), ("overview/price", ["src/price.ts"], "modified"), ("overview/legacy", ["src/legacy.ts"], "removed")])
        self.assertEqual([(e["from"], e["to"], e["relation"], e["cites"]) for e in got["edges"]],
                         [("Cart", "Price", "asks for", [{"path": "src/cart.ts", "line": 1, "end": 3, "side": "head"}]), ("Cart", "Legacy", "(no text on the arrow)", [{"path": "src/cart.ts", "line": 9, "end": 9, "side": "base"}])])
        self.assertEqual((got["facts"]["arrows_with_source"], got["facts"]["pack_chosen"], got["facts"]["packs"], got["facts"]["views"]), (2, "only", 1, [["overview", "architecture"]]))
        self.assertEqual(got["files"], ["src/cart.ts", "src/legacy.ts", "src/price.ts"])

    def test_the_same_arrow_in_two_views_is_one_claim_with_both_sources(self):
        again = [{**self.arrows[0], "citations": [{"path": "src/cart.ts", "line": 3}]}]
        got = self.read({"one": fakes.architecture(self.arrows[:1], self.boxes), "two": fakes.architecture(again, self.boxes), "three": self.steps})
        self.assertEqual([(e["kind"], e["views"], len(e["cites"])) for e in got["edges"]], [("architecture", ["one", "two"], 2), ("sequence", ["three"], 0)]); self.assertEqual([e["id"] for e in got["edges"]], ["a1", "a2"])
        twice = self.read({"one": fakes.architecture([self.arrows[0], self.arrows[0]], self.boxes)}); self.assertEqual([e["views"] for e in twice["edges"]], [["one"]])

    def test_a_tree_has_an_arrow_for_each_parent_and_a_timeline_has_none(self):
        tree = {"diagram_type": "tree", "nodes": [fakes.box("Root"), fakes.box("Leaf", parent="root")]}; line = {"diagram_type": "timeline", "events": [{"id": "e", "title": "First"}]}
        got = self.read({"tree": tree, "line": line}); self.assertEqual([(e["from"], e["to"], e["relation"]) for e in got["edges"]], [("Root", "Leaf", "contains")]); self.assertIn("First", [n["label"] for n in got["nodes"]])

    def test_files_named_in_a_text_count_as_named(self):
        doc = fakes.architecture([], [fakes.box("Tax", sublabel="api/tax.py, new rate"), fakes.box("Names", sublabel="see new-name.ts"), fakes.box("Init", sublabel="any __init__.pyc or src/price.tsx")])
        self.assertEqual(self.read({"one": doc})["files"], ["api/tax.py", "src/new-name.ts"])
        (self.root / "out/pr-pack.md").write_text("The page speaks of report.ts, and of price.ts, which two files are called.")
        self.assertEqual(readers.archify_pack(self.root / "out", [*CHANGED, "web/price.ts"])["files"], ["api/tax.py", "src/new-name.ts", "src/report.ts"])

    def test_of_several_packs_the_named_one_counts_and_otherwise_the_newest(self):
        one = lambda name: {"overview": fakes.architecture([], [fakes.box(name)])}
        for n, home in enumerate(("out/pack", "out/pack-2")): fakes.pack(self.root / home, one(home)); os.utime(self.root / home / "pr-pack.receipt.json", (100 + n, 100 + n))
        def read(answer): got = readers.archify_pack(self.root / "out", (), answer); return got["nodes"][0]["label"], got["facts"]["pack_chosen"], got["facts"]["packs"]
        self.assertEqual(read("The pack is in `out/pack`."), ("out/pack", "named", 2)); self.assertEqual(read("See /tmp/x/desk/out/pack/pr-pack.md for it."), ("out/pack", "named", 2)); self.assertEqual(read("In out/pack-2/pr-pack.html"), ("out/pack-2", "named", 2))
        self.assertEqual(read("Done."), ("out/pack-2", "newest", 2)); self.assertEqual(read("First out/pack, then out/pack-2."), ("out/pack-2", "newest", 2)); self.assertEqual(read("Everything is in out."), ("out/pack-2", "newest", 2))
        os.utime(self.root / "out/pack" / "pr-pack.receipt.json", (900, 900)); self.assertEqual(read(""), ("out/pack", "newest", 2))
        fakes.pack(self.root / "out", one("top")); self.assertEqual(read("Everything is in `out`."), ("top", "named", 3)); fakes.pack(self.root / "out/draft", one("draft"), ok=False); self.assertEqual(read("Everything is in `out/draft`.")[2], 3)

    def test_outputs_that_are_refused(self):
        self.refuses("no receipt of a finished pack, 0", readers.archify_pack, self.root); fakes.pack(self.root / "half", {"a": self.steps}, ok=False); self.refuses("1 of an unfinished one", readers.archify_pack, self.root / "half")
        for words, doc in (("type of diagram", {"diagram_type": "explainer"}), ("which is no box", fakes.architecture([{"from": "cart", "to": "nobody"}], self.boxes)), ("two boxes with the id", fakes.architecture([], self.boxes[:1] * 2)),
                           ("change of a box", fakes.architecture([], [fakes.box("Cart", change="moved")])), ("change of an arrow", fakes.architecture([{**self.arrows[0], "change": "moved"}], self.boxes)), ("KeyError", {"diagram_type": "architecture"})):
            with self.subTest(words): self.refuses(words, self.read, {"overview": doc})
        self.read(); path = self.root / "out/views/overview.json"; path.write_text(json.dumps({**json.loads(path.read_text()), "diagram_type": "tree"})); self.refuses("the receipt says architecture", readers.archify_pack, self.root / "out")
        path.unlink(); self.refuses("overview.json", readers.archify_pack, self.root / "out")


if __name__ == "__main__": unittest.main()
