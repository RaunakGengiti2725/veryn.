"""python3 test_make_pilot.py    Offline. Needs git."""
import contextlib, io, json, re, subprocess, tarfile, tempfile, unittest
from pathlib import Path

import pathlib, sys
sys.path.insert(0, str(pathlib.Path(__file__).resolve().parent))
import make_pilot  # noqa: E402

# PREREGISTRATION.md names these commits. A change of the made-up repositories needs a new amendment first.
COMMITS = {"shop": ("973ecc7c18f651868ef7bac175bd046f00fe6842", "8a9f8499ceaceff84fd73fb86a20cc5550bea71b"),
           "wide": ("9d21c3659ddbd121d52f443674dcf5ccde4078bf", "1b94aecd5c8f15422668d3a0c260d2a360853228"),
           "clinic": ("adb62cb74d3963e568e9e08ee8fdbab530ca26e2", "b3b68657040347b5de26dec8a26519d0e75da9c0")}
QUOTED = re.compile(r"""(?:from|import|import\(|export \* from)\s*\(?["']([^"']+)["']""")
PYTHON = re.compile(r"^(?:from\s+(\S+)\s+)?import\s+(\w+)", re.M)
JAVA = re.compile(r"^import (?:static )?[\w.]*?\b([A-Z]\w*)[\w.]*;", re.M)  # up to the first name with a capital letter, which is the type that has a file


class Pilot(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.box = tempfile.TemporaryDirectory(); cls.addClassCleanup(cls.box.cleanup); cls.root = Path(cls.box.name).resolve() / "pilot"
        with contextlib.redirect_stdout(io.StringIO()): make_pilot.main([str(cls.root)])
        cls.truth = json.loads((cls.root / "TRUTH.json").read_text())["repositories"]

    def files(self, name, branch):
        """Path to text, straight from the commit."""
        packed = subprocess.run(["git", "archive", branch], cwd=self.root / name, capture_output=True, check=True).stdout
        with tarfile.open(fileobj=io.BytesIO(packed)) as tar: return {m.name: tar.extractfile(m).read().decode() for m in tar if m.isfile()}

    def test_the_commits_are_those_of_the_registration(self): self.assertEqual({n: (t["base"], t["head"]) for n, t in self.truth.items()}, COMMITS)

    def test_every_import_in_the_text_is_in_the_truth_and_the_other_way_round(self):
        """Reads the files with a plain search, not with the list they were written from."""
        for name, t in self.truth.items():
            for side, branch in (("base", "main"), ("head", "pr")):
                found = set()
                for path, text in self.files(name, branch).items():
                    at = lambda m: text.count("\n", 0, m.end()) + 1
                    if path.endswith((".ts", ".tsx")): found |= {(path, at(m), m[1].rsplit("/", 1)[-1].split(".")[0]) for m in QUOTED.finditer(text)} | {(path, at(m), "?") for m in re.finditer(r"import\(\w", text)}
                    if path.endswith(".py"): found |= {(path, at(m), {"api": m[2]}.get(m[1], (m[1] or m[2]).rsplit(".", 1)[-1])) for m in PYTHON.finditer(text)}
                    if path.endswith(".java"): found |= {(path, at(m), m[1]) for m in JAVA.finditer(text)}
                words = {"the name is computed when the program runs": "?", "the file was deleted by this change": "Stray" if name == "clinic" else "legacy"}
                known = {(r["from"], r["last"], r["to"].rsplit("/", 1)[-1].split(".")[0]) for r in t["imports"] if r["side"] == side and r["kind"] == "import"}
                known |= {(u["from"], u["last"], words.get(u["why"], {"src/page.tsx": "react", "api/routes.py": "os", "src/main/java/example/clinic/owner/Owner.java": "List"}.get(u["from"]))) for u in t["unknown"] if u["side"] == side}
                self.assertEqual(found, known, f"{name} {side}"); self.assertTrue(found)

    def test_who_depends_on_the_change(self):
        shop, wide = self.truth["shop"], self.truth["wide"]
        self.assertEqual(shop["one_step"]["head"], ["api/invoice.py", "src/cart.ts", "src/half.ts", "src/index.ts", "src/labels.ts", "src/lazy.ts", "src/price.test.ts", "src/rates.ts", "src/twice.ts", "tests/test_tax.py"])
        self.assertEqual(set(shop["one_step"]["base"]) - set(shop["one_step"]["head"]), {"src/broken.ts"}); self.assertEqual(shop["two_steps"], dict.fromkeys(("base", "head"), ["api/routes.py", "src/checkout.ts"]))
        self.assertEqual((len(wide["changed"]), len(wide["one_step"]["head"]), wide["two_steps"]["head"]), (40, 40, []))
        self.assertEqual({r["to"] for r in shop["imports"] if r["kind"] == "passage"}, {"api/__init__.py"}); short = lambda paths: [p.rsplit("/", 1)[-1] for p in paths]; clinic = self.truth["clinic"]
        self.assertEqual((short(clinic["changed"]), short(clinic["one_step"]["head"]), short(clinic["two_steps"]["head"])), (["Named.java", "Pet.java", "Stray.java"], ["Owner.java", "Kinds.java", "Names.java", "PetPage.java"], ["Start.java"])); self.assertEqual(set(short(clinic["one_step"]["base"])) - set(short(clinic["one_step"]["head"])), {"Lost.java"})
        self.assertEqual(sorted({(r["from"].rsplit("/", 1)[-1], r["to"].rsplit("/", 1)[-1], r["kind"]) for r in clinic["imports"] if r["kind"] != "import"}), [("Full.java", "Pet.java", "full name in the code"), ("Owner.java", "Pet.java", "same package"), ("Pet.java", "Named.java", "import of the whole package"), ("PetTests.java", "Pet.java", "same package")])

    def test_a_folder_that_exists_is_refused(self):
        with self.assertRaises(make_pilot.Stop): make_pilot.main([str(self.root)])

    def test_an_import_of_a_file_that_is_not_there_is_refused(self):
        with self.assertRaises(make_pilot.Stop): make_pilot.truth({"a.ts": ([make_pilot.I("x", "b.ts")], make_pilot.SAME)})


if __name__ == "__main__": unittest.main()
