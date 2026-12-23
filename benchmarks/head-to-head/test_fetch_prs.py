"""python3 test_fetch_prs.py    Offline. The remotes are small repositories on this disk, made with git fast-import."""
import contextlib, hashlib, importlib.util, io, json, os, subprocess, tempfile, unittest
from pathlib import Path

spec = importlib.util.spec_from_file_location("fetch_prs", Path(__file__).with_name("fetch_prs.py"))
f = importlib.util.module_from_spec(spec); spec.loader.exec_module(f)
ENV = {**{k: v for k, v in os.environ.items() if not k.startswith("GIT_")}, "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}


def run(*args, cwd, data=None):
    return subprocess.run(["git", *args], cwd=cwd, env=ENV, input=data, capture_output=True, check=True).stdout.decode().strip()


class History:
    """Writes a history as a fast-import stream. files maps a path to its text, None deletes it."""
    def __init__(self): self.out, self.n = [], 0

    def commit(self, subject, files, writer="Ann <ann@example.com>", onto=None, merge=None, branch="main"):
        self.n += 1
        self.out.append(f"commit refs/heads/{branch}\nmark :{self.n}\ncommitter {writer} {1700000000 + self.n} +0000\ndata {len(subject.encode())}\n{subject}\n".encode())
        if onto: self.out.append(f"from :{onto}\n".encode())
        if merge: self.out.append(f"merge :{merge}\n".encode())
        for path, text in files.items():
            if text is None: self.out.append(f"D {path}\n".encode()); continue
            mode, body = ("120000", text[5:]) if text.startswith("LINK:") else ("100644", text)
            self.out.append(f"M {mode} inline {path}\ndata {len(body.encode())}\n{body}\n".encode())
        return self.n

    def save(self, folder):
        folder.mkdir(parents=True); run("init", "-q", "--bare", cwd=folder)
        marks = folder / "marks"; run("fast-import", "--quiet", f"--export-marks={marks}", cwd=folder, data=b"".join(self.out))
        run("config", "uploadpack.allowFilter", "true", cwd=folder); run("config", "uploadpack.allowAnySHA1InWant", "true", cwd=folder)
        return dict(line.split() for line in marks.read_text().splitlines())


def three(tag, ext="ts"): return {f"src/{n}{tag}.{ext}": f"export const {n} = '{tag}'\n" for n in "abc"}


class Rule(unittest.TestCase):
    def setUp(self):
        self.box = tempfile.TemporaryDirectory(); self.addCleanup(self.box.cleanup); self.root = Path(self.box.name).resolve()
        self.b1 = self.root / "b1.jsonl"; self.b1.write_text('{"id": "bac-bench::outline-ghsa-1", "repo": "outline/outline"}\n')

    def fetch(self, histories, reserve=None, b1=None, languages=("ts",)):
        """histories: {repo: (History, mark of the pinned commit)}. Returns exit code, PRS.json, WALK.tsv and the marks."""
        rows, marks = [], {}
        for repo, (h, pin) in histories.items():
            marks[repo] = h.save(self.root / "remote" / (repo + ".git"))
            rows.append({"id": repo.replace("/", "-"), "repo": repo, "pin": marks[repo][f":{pin}"], "languages": list(languages)})
        kept = [r for r in rows if r["repo"] != reserve]; spare = [r for r in rows if r["repo"] == reserve]
        listing = self.root / "repositories.json"
        listing.write_text(json.dumps({"rows": kept, "reserve": spare[0] if spare else None}))
        out = self.root / "out"
        with contextlib.redirect_stdout(io.StringIO()) as said:
            code = f.main([str(out), "--repositories", str(listing), "--b1-file", str(b1 or self.b1), "--from", f"file://{self.root}/remote/{{repo}}.git"])
        self.said = said.getvalue()
        return code, json.loads((out / "PRS.json").read_text()), (out / "WALK.tsv").read_text(), marks

    def reasons(self, walk): return [line.split("\t")[3] for line in walk.splitlines()[1:]]

    def test_takes_the_first_that_fits_and_names_why_the_newer_ones_do_not(self):
        h = History(); h.commit("start", {"readme.md": "x\n"})
        h.commit("feat: too old to matter (#1)", three("old"))
        right = h.commit("feat: this one (#2)", three("yes"))
        h.commit("feat: tests only (#3)", {f"src/__tests__/{n}.test.ts": "x\n" for n in "abc"})
        h.commit("feat: two files (#4)", {"src/a.ts": "1\n", "src/b.ts": "1\n"})
        h.commit("feat: docs and one source (#5)", {"docs/a.md": "1\n", "docs/b.md": "1\n", "src/one.ts": "1\n"})
        h.commit("feat: far too many (#6)", {f"many/{i}.ts": "1\n" for i in range(33)})
        h.commit("chore: bump (#7)", three("bump"), writer="dependabot[bot] <49699333+dependabot[bot]@users.noreply.github.com>")
        h.commit("no number here", three("plain"))
        h.commit("feat: heavy (#8)", {**three("big"), "data.bin": "x" * (f.BYTES + 1)})
        pin = h.commit("feat: the pinned one is never taken (#9)", three("pin"))
        code, doc, walk, marks = self.fetch({"o/n": (h, pin)}); m = marks["o/n"]; pr = doc["prs"][0]
        self.assertEqual(code, 0)
        self.assertEqual((pr["number"], pr["head"], pr["base"]), (2, m[f":{right}"], m[f":{right - 1}"]))
        self.assertEqual(self.reasons(walk), [f"{f.BYTES + 1 + sum(len(t) for t in three('big').values())} bytes of changed files", "no pull request number", "written by a bot",
            "33 changed files", "1 changed source files that are no tests", "2 changed files", "0 changed source files that are no tests", "TAKEN"])
        self.assertNotIn(m[f":{pin}"], walk)
        self.assertEqual((pr["changed_files"], pr["source_files"], pr["languages"], pr["added_lines"], pr["merged_as"]), (3, 3, ["ts"], 3, "one commit"))

    def test_the_repository_is_ready_for_both_tools(self):
        h = History(); h.commit("start", {"CLAUDE.md": "read me\n", "src/a.ts": "1\n"}); right = h.commit("feat: x (#2)", three("yes")); pin = h.commit("later", {"z": "z\n"})
        _, doc, _, marks = self.fetch({"o/n": (h, pin)}); repo = self.root / "out/prs/o-n"
        self.assertEqual(run("rev-parse", "HEAD", cwd=repo), marks["o/n"][f":{right}"])
        self.assertEqual(run("branch", "--show-current", cwd=repo), "pr"); self.assertEqual(run("remote", cwd=repo), "")
        self.assertEqual(run("merge-base", "main", "pr", cwd=repo), doc["prs"][0]["base"]); self.assertEqual(run("status", "--porcelain", cwd=repo), "")
        self.assertEqual(run("diff", "--name-only", "main...pr", cwd=repo).splitlines(), sorted(three("yes")))
        self.assertEqual((doc["prs"][0]["agent_files"], doc["prs"][0]["files_in_repository"]), (["CLAUDE.md"], 5)); self.assertFalse((repo / "z").exists())
        self.assertIn("by hand", doc["b1_list"])
        self.assertEqual(doc["rule_sha256"], hashlib.sha256(Path(f.__file__).read_bytes()).hexdigest())

    def test_a_merge_commit_is_the_pull_request_as_merged(self):
        h = History(); a = h.commit("start", {"src/a.ts": "1\n"}); side = h.commit("work", three("side"), onto=a, branch="side")
        main = h.commit("meanwhile", {"other.md": "1\n"}, onto=a); m = h.commit("Merge pull request #12 from ann/side", three("side"), onto=main, merge=side)
        pin = h.commit("later", {"z": "z\n"})
        code, doc, _, marks = self.fetch({"o/n": (h, pin)})
        self.assertEqual(code, 0); pr = doc["prs"][0]
        self.assertEqual((pr["number"], pr["merged_as"], pr["base"], pr["head"]), (12, "merge commit", marks["o/n"][f":{main}"], marks["o/n"][f":{m}"]))
        self.assertEqual(pr["paths"], sorted(three("side")))

    def test_a_merge_that_moves_a_file_is_read_without_file_contents(self):
        """Seen with umami. "git show" looks for renames in a merge, which needs the contents of the files, and only their names are here."""
        body = "".join(f"line {i}\n" for i in range(30)); h = History(); a = h.commit("start", {"src/old.ts": body, "src/older.ts": body + "x\n"})
        side = h.commit("work", {"src/older.ts": None, "src/moved.ts": body + "y\n", **three("yes")}, onto=a, branch="side"); main = h.commit("meanwhile", {"other.md": "1\n"}, onto=a)
        right = h.commit("Merge pull request #3 from ann/side", {"src/older.ts": None, "src/moved.ts": body + "y\n", **three("yes")}, onto=main, merge=side)
        side = h.commit("small work", {"src/old.ts": None, "src/new.ts": body + "z\n"}, onto=right, branch="side"); main = h.commit("meanwhile again", {"other.md": "2\n"}, onto=right)
        h.commit("Merge pull request #4 from ann/side", {"src/old.ts": None, "src/new.ts": body + "z\n"}, onto=main, merge=side); pin = h.commit("later", {"z": "z\n"})
        code, doc, walk, marks = self.fetch({"o/n": (h, pin)}); pr = doc["prs"][0]
        self.assertEqual(self.reasons(walk), ["2 changed files", "no pull request number", "TAKEN"]); self.assertEqual((code, pr["number"], pr["head"], pr["changed_files"]), (0, 3, marks["o/n"][f":{right}"], 5))

    def test_a_merge_of_a_bot_branch_is_passed_over(self):
        for writer, branch in (("renovate[bot] <r@x>", "ann/side"), ("Ann <ann@example.com>", "dependabot/npm/x")):
            above = ["1" * 40, "2" * 40]; old = f.git
            f.git = lambda *a, **k: writer if "--format=%an <%ae>" in a else f"Merge pull request #3 from {branch}"
            try: self.assertEqual(f.judge(None, {"languages": ["ts"]}, "3" * 40, above)[0], "written by a bot")
            finally: f.git = old

    def test_a_person_who_merges_a_bot_does_not_make_it_a_pull_request_and_side_branches_are_not_searched(self):
        h = History(); a = h.commit("start", {"a": "a\n"}); fits = h.commit("feat: only on the side (#50)", three("side"), onto=a, branch="side")
        tip = h.commit("bump", three("bot"), writer="renovate[bot] <r@x>", onto=fits, branch="side"); main = h.commit("meanwhile", {"b": "b\n"}, onto=a)
        h.commit("Merge pull request #51 from ann/side", {**three("side"), **three("bot")}, onto=main, merge=tip); pin = h.commit("pin", {"a": "p\n"})
        code, doc, walk, _ = self.fetch({"o/n": (h, pin)})
        self.assertEqual((code, doc["prs"], self.reasons(walk)), (3, [], ["written by a bot", "no pull request number"]))

    def test_people_whose_name_contains_bot_are_no_bots(self):
        for name in ("Abbott <a@x>", "Botond Szabo <b@x>", "Talbot <t@x>"): self.assertIsNone(f.BOT.search(name), name)
        for name in ("umami-bot <x@x>", "github-actions <x@x>", "web bot <x@x>"): self.assertTrue(f.BOT.search(name), name)

    def test_goes_deeper_than_the_first_fetch(self):
        h = History(); h.commit("start", {"a": "a\n"}); right = h.commit("feat: deep (#2)", three("yes"))
        for i in range(9): h.commit(f"step {i}", {"a": f"{i}\n"})
        pin, old = h.commit("pin", {"a": "p\n"}), f.DEPTHS; f.DEPTHS = (3, 6, 30)
        try: code, doc, walk, marks = self.fetch({"o/n": (h, pin)})
        finally: f.DEPTHS = old
        self.assertEqual((code, doc["prs"][0]["head"], doc["prs"][0]["commits_walked"]), (0, marks["o/n"][f":{right}"], 10)); self.assertEqual(self.reasons(walk).count("TAKEN"), 1)

    def test_no_pull_request_is_a_missing_row_and_not_a_silent_pass(self):
        h = History(); h.commit("start", {"a": "a\n"}); h.commit("one", {"a": "b\n"}); pin = h.commit("two", {"a": "c\n"})
        code, doc, walk, _ = self.fetch({"o/n": (h, pin)})
        self.assertEqual((code, doc["prs"]), (3, [])); self.assertIn("no pull request in", doc["notes"][0]); self.assertIn("note: o/n", self.said)

    def test_a_held_out_repository_is_replaced_once(self):
        def one(): h = History(); h.commit("start", {"a": "a\n"}); h.commit("feat: x (#2)", three("yes")); return h, h.commit("pin", {"a": "p\n"})
        code, doc, _, _ = self.fetch({"outline/outline": one(), "o/n": one(), "spare/one": one()}, reserve="spare/one")
        self.assertEqual((code, [p["repo"] for p in doc["prs"]]), (0, ["spare/one", "o/n"])); self.assertIn("is in B1, replaced by spare/one", doc["notes"][0])

    def test_two_held_out_repositories_leave_a_gap(self):
        def one(): h = History(); h.commit("start", {"a": "a\n"}); h.commit("feat: x (#2)", three("yes")); return h, h.commit("pin", {"a": "p\n"})
        self.b1.write_text("outline/outline\nbac-bench::gogs-gogs-ghsa-1\n")
        code, doc, _, _ = self.fetch({"outline/outline": one(), "gogs/gogs": one(), "spare/one": one()}, reserve="spare/one")
        self.assertEqual((code, [p["repo"] for p in doc["prs"]], len(doc["notes"])), (3, ["spare/one"], 2)); self.assertIn("no reserve left", doc["notes"][1])

    def test_the_list_is_matched_by_whole_names(self):
        self.b1.write_text("x/umami-software/umami-extra bac-bench::umamix-1 https://github.com/bevyengine/bevy.git\n"); listed = f.held_out(self.b1)
        self.assertEqual([listed(r) for r in ("umami-software/umami", "bevyengine/bevy", "gogs/gogs")], [False, True, False])

    def test_a_link_out_of_the_repository_is_not_followed(self):
        h = History(); h.commit("start", {"a": "a\n"}); h.commit("feat: x (#2)", {**three("yes"), "src/evil": "LINK:/etc/hosts", "src/up": "LINK:../../outside", "src/fine": "LINK:aa"})
        pin = h.commit("pin", {"a": "p\n"}); _, doc, _, _ = self.fetch({"o/n": (h, pin)}); repo = self.root / "out/prs/o-n"
        self.assertEqual(doc["prs"][0]["links_outside"], ["src/evil", "src/up"]); self.assertFalse((repo / "src/evil").is_symlink()); self.assertEqual(run("status", "--porcelain", cwd=repo), "")

    def test_an_existing_folder_is_left_alone(self):
        (self.root / "out").mkdir()
        with self.assertRaisesRegex(f.Stop, "exists already"): f.main([str(self.root / "out"), "--b1-file", str(self.b1)])
        with self.assertRaisesRegex(f.Stop, "is no folder"): f.main([str(self.root / "no/out"), "--b1-file", str(self.b1)])

    def test_a_changed_list_stops_the_run(self):
        class Done: returncode, stdout = 0, b"not the pinned file"
        old = f.subprocess.run; f.subprocess.run = lambda *a, **k: Done
        try:
            with self.assertRaisesRegex(f.Stop, "SHA-256 differs"): f.held_out(None)
        finally: f.subprocess.run = old

    def test_the_real_list_of_repositories_is_complete(self):
        doc = json.loads(Path(f.__file__).with_name("repositories.json").read_text()); rows = doc["rows"] + [doc["reserve"]]
        self.assertEqual((len(doc["rows"]), len({r["id"] for r in rows}), len({r["repo"] for r in rows})), (6, 7, 7))
        for r in rows: self.assertRegex(r["pin"], r"^[0-9a-f]{40}$"); self.assertTrue(set(r["languages"]) <= set(f.SOURCE) and r["languages"])


if __name__ == "__main__": unittest.main()
