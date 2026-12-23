"""python3 -I test_truth.py    Tests of truth.py and of the judges, on made-up files only. Nothing of Archify or veryn runs. The tests that ask
the real judges need node, bun and a TypeScript compiler (H2H_TYPESCRIPT, or ../typescript-for-judges/typescript-6.0.3.js)."""
import contextlib, io, json, os, shutil, sys, tempfile, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.dont_write_bytecode = True
sys.path[:0] = [str(HERE), str(HERE / "judges")]
import judge_java, make_pilot, truth  # noqa: E402
from fetch_prs import Stop, git  # noqa: E402

COMPILER = Path(os.environ.get("H2H_TYPESCRIPT", HERE.parent / "typescript-for-judges/typescript-6.0.3.js"))
PROGRAMS = {n: shutil.which(n) and os.path.realpath(shutil.which(n)) for n in ("node", "bun")}
READY = COMPILER.is_file() and all(PROGRAMS.values()) and sys.platform == "darwin"


def quiet(function, *args, **more):
    with contextlib.redirect_stdout(io.StringIO()): return function(*args, **more)


class Java(unittest.TestCase):
    def rows(self, **files):
        """name: text. The file is <name>.java, its folder does not matter to the judge."""
        return [(r[0].removesuffix(".java"), *r[1:3], r[4], r[6], r[7].removesuffix(".java")) for r in judge_java.judge([judge_java.Unit(f"{n}.java", t) for n, t in files.items()])]

    def test_each_form_of_an_import_statement(self):
        shop = {"Owner": "package a.owner;\npublic class Owner { public static class Name {} static int count() { return 1; } }"}
        for text, form in (("import a.owner.Owner;", "import"), ("import a.owner.Owner.Name;", "import"), ("import static a.owner.Owner.count;", "static"), ("import static a.owner.Owner.*;", "static"), ("import a.owner.Owner.*;", "wildcard")):
            with self.subTest(text): self.assertEqual(self.rows(**shop, Use=f"package a.web;\n\n{text}\nclass Use {{}}"), [("Use", 3, 3, form, "file", "Owner")])
        self.assertEqual(self.rows(**shop, Use="package a.web;\nimport a . owner\n  .Owner ;\nclass Use {}"), [("Use", 2, 3, "import", "file", "Owner")])

    def test_an_import_of_a_package_names_no_file_and_only_what_is_used_stands_beside(self):
        got = self.rows(Owner="package a.owner;\nclass Owner {}", Pet="package a.owner;\nclass Pet {}", Use="package a.web;\nimport a.owner.*;\nclass Use {\n  Owner o;\n}")
        self.assertEqual(got, [("Use", 2, 2, "wildcard", "outside", ""), ("Use", 4, 4, "other:package", "file", "Owner")])

    def test_a_type_of_the_same_package_stands_beside(self):
        got = self.rows(Owner="package a;\nclass Owner {}", Use="package a;\nclass Use {\n  // Owner\n  String s = \"Owner\"; char c = 'O';\n  Owner o;\n}"); self.assertEqual(got, [("Use", 5, 5, "other:same-package", "file", "Owner")])
        self.assertEqual(self.rows(Owner="package a;\nclass Owner {}", Use="package a;\nimport other.Owner;\nclass Use { Owner o; }"), [("Use", 2, 2, "import", "outside", "")])
        self.assertEqual(self.rows(Owner="package a;\nclass Owner {}", Use="package a;\nclass Use { int OwnerCount, myOwner; Object x = this.Owner; }"), [])

    def test_a_full_name_in_the_code_stands_beside(self):
        self.assertEqual(self.rows(Owner="package a.owner;\nclass Owner {}", Use="package a.web;\nclass Use {\n  a.owner.Owner o; }"), [("Use", 3, 3, "other:qualified", "file", "Owner")])

    def test_comments_strings_and_code_are_no_import(self):
        got = self.rows(Owner="package a.owner;\npublic record Owner(int id) {}", Use='/* import a.owner.Owner; */\n// import a.owner.Owner;\npackage a.web;\nclass Use { String s = "import a.owner.Owner;"; String t = """\n  import a.owner.Owner;\n  """; }'); self.assertEqual(got, [])

    def test_every_kind_of_type_and_only_the_outer_ones(self):
        for kind in ("class Owner", "interface Owner", "enum Owner", "record Owner()", "@interface Owner"):
            with self.subTest(kind): self.assertEqual(self.rows(F=f"package a.b;\npublic {kind} {{ }}", Use="package c;\nimport a.b.Owner;\nclass Use {}"), [("Use", 2, 2, "import", "file", "F")])
        self.assertEqual(self.rows(F="package a.b;\nclass Outer { class Owner {} }", Use="package c;\nimport a.b.Owner;\nclass Use {}"), [("Use", 2, 2, "import", "outside", "")])

    def test_two_files_with_the_same_type_are_not_settled(self):
        got = self.rows(One="package a;\nclass Owner {}", Two="package a;\nclass Owner {}", Use="package c;\nimport a.Owner;\nclass Use {}"); self.assertEqual({r[4:] for r in got}, {("file?", "One"), ("file?", "Two")})


class Settle(unittest.TestCase):
    def row(self, start="a.ts", to="c.ts", second=None, form="import", status="file", line=1, last=None): return {"from": start, "first": line, "last": last or line, "at": line, "form": form, "spec": "./c", "status": status, "to": to, "second": to if second is None else second}
    def settle(self, *rows, judges=2, changed=("c.ts", "c.d.ts", "c.js")): got = truth.settle([(rows, judges)], set(changed)); return [got[k] for k in ("imports", "disputed", "beside", "graph")]

    def test_both_judges_agree(self): self.assertEqual(self.settle(self.row(last=3), self.row(line=7)), [[["a.ts", "c.ts", [[1, 3], [7, 7]]]], [], [], [["a.ts", "c.ts"]]])
    def test_only_one_judge_or_two_answers_are_disputed(self):
        self.assertEqual(self.settle(self.row(second="-")), [[], [["a.ts", "c.ts", [[1, "./c", "c.ts", None]]]], [], []])
        self.assertEqual(self.settle(self.row(to="", status="missing", second="c.ts")), [[], [["a.ts", "c.ts", [[1, "./c", None, "c.ts"]]]], [], []])
        self.assertEqual(self.settle(self.row(second="c.js"))[1], [["a.ts", "c.js", [[1, "./c", "c.ts", "c.js"]]], ["a.ts", "c.ts", [[1, "./c", "c.ts", "c.js"]]]])
    def test_only_the_compiler_decides_about_declarations(self):
        self.assertEqual(self.settle(self.row(to="c.d.ts", second="-")), [[["a.ts", "c.d.ts", [[1, 1]]]], [], [], [["a.ts", "c.d.ts"]]])
        got = self.settle(self.row(to="c.d.ts", second="c.js")); self.assertEqual((got[0], [d[:2] for d in got[1]]), ([["a.ts", "c.d.ts", [[1, 1]]]], [["a.ts", "c.js"]]))
        for name, is_one in (("c.d.ts", True), ("c.d.mts", True), ("c.d.cts", True), ("c.d.css.ts", True), ("c.ts", False), ("d.ts", False), ("cd.ts", False)):
            with self.subTest(name): self.assertEqual(bool(truth.DECLARATION.search(name)), is_one)
    def test_agreed_goes_before_disputed_and_disputed_before_beside(self):
        for more in ([], [self.row(second="-")]): self.assertEqual(self.settle(*more, self.row(line=2), self.row(line=3, form="other:mock"))[:3], [[["a.ts", "c.ts", [[2, 2]]]], [], []])
        got = self.settle(self.row(second="-"), self.row(line=3, form="other:mock")); self.assertEqual((len(got[1]), got[2]), (1, []))
    def test_what_is_no_import_statement_stands_beside(self):
        self.assertEqual(self.settle(self.row(line=4, form="other:mock"), self.row(line=2, form="other:url"))[1:], [[], [["a.ts", "c.ts", [2, 4], ["mock", "new URL"]]], []]); self.assertEqual(self.settle(self.row(form="other:glob"), self.row(form="other:reference")), [[], [], [], []])
    def test_one_judge_is_enough_where_there_is_only_one(self):
        self.assertEqual(self.settle(self.row(second=""), judges=1)[0], [["a.ts", "c.ts", [[1, 1]]]]); self.assertEqual([len(x) for x in self.settle(self.row(second="", status="file?"), judges=1)], [0, 1, 0, 0]); self.assertEqual(self.settle(self.row(to="", status="outside", second=""), judges=1), [[], [], [], []])
    def test_only_the_change_is_listed_but_the_graph_is_whole(self): self.assertEqual(self.settle(self.row(to="z.ts"), self.row(start="c.ts")), [[], [], [], [["a.ts", "z.ts"]]])
    def test_steps_leave_out_the_change(self): self.assertEqual(truth.steps({"changed": ["c", "d"], "graph": [["b", "c"], ["a", "b"], ["d", "b"], ["d", "c"], ["z", "a"], ["b", "a"], ["x", "c"], ["x", "b"]]}), {"one_step": ["b", "x"], "two_steps": ["a"]})


@unittest.skipUnless(READY, "needs macOS, node, bun and a TypeScript compiler")
class Judges(unittest.TestCase):
    """The real judges on made-up repositories whose truth is known."""
    @classmethod
    def setUpClass(cls):
        cls.box = Path(tempfile.mkdtemp(prefix="truth-")).resolve(); quiet(make_pilot.main, [str(cls.box / "pilot")]); quiet(truth.pilot, cls.box / "pilot", cls.box / "known"); quiet(truth.judge, cls.box / "pilot", cls.box / "judged", [str(COMPILER)], PROGRAMS)

    def test_the_judges_find_what_the_generator_knows(self):
        for name in ("shop", "wide"):
            known, found = (truth.load(self.box / f, name) for f in ("known", "judged")); self.assertEqual(len(known["sides"]["head"]["imports"]), {"shop": 11, "wide": 40}[name]); self.assertEqual(known["base"], found["base"])
            for side in truth.SIDES:
                k, f = known["sides"][side], found["sides"][side]; self.assertEqual([k["changed"], k["files"]], [f["changed"], f["files"]]); self.assertEqual(f["disputed"], [])
                # The two differences that we expect, and no other: nobody judges Python here, and one file has a syntax error.
                self.assertEqual([i for i in k["imports"] if i not in f["imports"]], [i for i in k["imports"] if i[0].endswith(".py")]); self.assertEqual([i for i in f["imports"] if i not in k["imports"]], []); self.assertEqual(f["errors"], ["src/half.ts"] if name == "shop" else [])
                self.assertEqual([p for p in k["read"] if p not in f["read"]], [p for p in k["files"] if not p.endswith((".ts", ".tsx"))])
            self.assertEqual(found["two_steps"], [p for p in known["two_steps"] if not p.endswith(".py")])

    def test_the_java_judge_finds_what_the_generator_knows(self):
        known, found = (truth.load(self.box / f, "clinic") for f in ("known", "judged"))
        for side, imports in (("base", 5), ("head", 4)):
            k, f = known["sides"][side], found["sides"][side]; self.assertEqual((len(k["imports"]), len(k["beside"])), (imports, 4)); self.assertEqual(f["read"], [p for p in k["files"] if p.endswith(".java")])
            for key in ("imports", "beside", "graph", "changed", "files", "disputed", "errors"):
                with self.subTest(f"{key}, {side}"): self.assertEqual(k[key], f[key])
        self.assertEqual((found["one_step"], found["two_steps"]), (known["one_step"], known["two_steps"])); self.assertEqual(found["two_steps"], ["src/main/java/example/clinic/app/Start.java"])

    def test_a_truth_that_was_changed_is_refused(self):
        folder = self.box / "changed"; shutil.copytree(self.box / "judged", folder); path = folder / "wide.json"; path.write_text(path.read_text().replace("part01", "part02", 1))
        with self.assertRaises(Stop): truth.load(folder, "wide")
        self.assertEqual(truth.load(folder, "shop")["id"], "shop")

    def test_never_writes_into_a_folder_that_exists(self):
        for call in (lambda: truth.pilot(self.box / "pilot", self.box / "known"), lambda: truth.judge(self.box / "pilot", self.box / "judged", [str(COMPILER)], PROGRAMS)):
            with self.assertRaises(Stop): call()

    def test_other_forms(self):
        """A declaration file, a name that only one judge can follow, a mock, a package of the workspace, and Java."""
        files = {"package.json": '{"name": "x", "private": true, "workspaces": ["packages/*"]}', "packages/kit/package.json": '{"name": "@x/kit", "main": "./index.ts"}', "packages/kit/index.ts": "export const kit = @@;", "types.d.ts": "export type T = @@;", "tsconfig.json": '{"compilerOptions": {"module": "esnext", "moduleResolution": "bundler", "allowJs": true}}',
                 "ext.js": "exports.e = @@;", "ext.d.ts": "export const e: 1;", "one.ts": 'import type { T } from "./types";\nimport { e } from "./ext";\nimport { kit } from "@x/kit";\nexport const o: T = e + kit;', "one.test.ts": 'import { vi } from "vitest";\nvi.mock("./one");', "plain.ts": "export const nothing = 1;",
                 "j/Owner.java": "package a;\npublic class Owner { int x = @@; }", "j/Use.java": "package b;\nimport a.Owner;\nclass Use {}", "j/Near.java": "package a;\nclass Near { Owner o; }"}
        folder = self.box / "forms"; repo = folder / "forms"; repo.mkdir(parents=True); git("init", "-q", "--template=", "-b", "main", cwd=repo); who = ("-c", "user.name=x", "-c", "user.email=x@example.invalid", "-c", "commit.gpgsign=false")
        def commit(n):
            for name, text in files.items(): (repo / name).parent.mkdir(parents=True, exist_ok=True); (repo / name).write_text(text.replace("@@", str(n)) + "\n")
            git("add", "-A", cwd=repo); git(*who, "commit", "-q", "-m", "x", cwd=repo); return git("rev-parse", "HEAD", cwd=repo).strip()
        base = commit(1); (repo / "one.ts").write_text(""); git("checkout", "-q", "-b", "pr", cwd=repo); files["one.ts"] += "\n// @@"; head = commit(2)
        changed = sorted(git("diff", "--name-only", base, head, cwd=repo).split()); self.assertEqual(changed, ["ext.js", "j/Owner.java", "one.ts", "packages/kit/index.ts", "types.d.ts"])
        (folder / "TRUTH.json").write_text(json.dumps({"repositories": {"forms": {"base": base, "head": head, "changed": changed}}})); quiet(truth.judge, folder, self.box / "forms-judged", [str(COMPILER)], PROGRAMS); doc = truth.load(self.box / "forms-judged", "forms"); side = doc["sides"]["head"]
        self.assertEqual(side["imports"], [["j/Use.java", "j/Owner.java", [[2, 2]]], ["one.ts", "packages/kit/index.ts", [[3, 3]]], ["one.ts", "types.d.ts", [[1, 1]]]]); self.assertEqual(side["disputed"], [["one.ts", "ext.js", [[2, "./ext", "ext.d.ts", "ext.js"]]]])
        self.assertEqual(side["beside"], [["j/Near.java", "j/Owner.java", [2], ["same package"]], ["one.test.ts", "one.ts", [2], ["mock"]]]); self.assertIn("plain.ts", side["read"]); self.assertEqual(doc["judges"][0].split()[0], "TypeScript"); self.assertTrue(doc["judges"][0].endswith(f"typescript.js with SHA-256 {truth.run.digest(COMPILER)}")); self.assertEqual(doc["judges"][1].split()[0], "Bun")

    def test_the_sample_is_the_same_each_time_and_not_the_first_rows(self):
        some = truth.sample(self.box / "judged", "wide"); self.assertEqual(some, truth.sample(self.box / "judged", "wide")); self.assertEqual((len(some), len({tuple(r) for r in some})), (20, 20)); self.assertNotEqual(some, sorted(some)); self.assertEqual({r[0] for r in some}, {"base", "head"}); self.assertEqual(len(truth.sample(self.box / "judged", "shop", 99)), 20)


if __name__ == "__main__": unittest.main()
