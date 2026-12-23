#!/usr/bin/env python3
"""python3 -I test_run.py    Tests of run.py. Both tools, Node and Claude Code are made-up programs here: nothing of Archify, of
veryn or of a model runs, and nothing is learned about them. The tests that need sandbox-exec are skipped off macOS."""
import contextlib, io, json, os, re, shutil, socket, subprocess, sys, tempfile, time, unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import make_pilot, run, truth  # noqa: E402

FREE = run.FREE_BYTES  # the real limit. All tests but one run without it, because they must not depend on this disk

MAC = sys.platform == "darwin"
os.environ["PATH"] = f"{Path(run.real_git()).parent}:{os.environ['PATH']}"  # the lookup program of macOS is slow
# The made-up programs. Each reads what it has to do from modes.json in the folder PROGRAMS, because a run gets no variable of
# ours, and the program of veryn is a copy in another folder.
COMMON = f"""#!{sys.executable} -I
import json, os, socket, subprocess, sys, time
from pathlib import Path
home = Path("PROGRAMS"); do = json.loads((home / "modes.json").read_text()); args = sys.argv[1:]
def told():
    said = {{"args": args, "cwd": os.getcwd(), "env": dict(os.environ)}}
    git = subprocess.run(["git", "rev-parse", "main", "pr"], cwd=do["repo_in"] if "repo_in" in do else ".", capture_output=True, text=True); said["git"] = git.stdout.split(); said["git_errors"] = git.stderr
    said["which_git"] = subprocess.run(["/usr/bin/which", "git"], capture_output=True, text=True).stdout.strip()
    try: (home / "outside.txt").write_text("x"); said["wrote"] = "yes"
    except OSError as e: said["wrote"] = e.strerror
    try: socket.create_connection(("127.0.0.1", do.get("port", 9)), 1).close(); said["net"] = "open"
    except OSError as e: said["net"] = e.strerror
    return said
"""
NODE = COMMON + """
if args == ["--version"]: print("v20.20.0"); sys.exit()
language, out, repo = args[args.index("--language") + 1] if "--language" in args else None, Path(args[args.index("--out") + 1]), args[3]; os.chdir(repo); print(json.dumps(told()), file=sys.stderr)
if language is None: print(json.dumps({"diagnostics": [{"code": "extract/adapter-ambiguous", "message": "More than one language adapter matches"}]})); sys.exit(2)
mode = do.get(language, "ok")
if mode == "slow": time.sleep(60)
if mode == "diagnosed": print(json.dumps({"diagnostics": [{"code": "too-large", "message": "more than allowed"}]})); sys.exit(2)
if mode == "broken": print("no json"); print("something broke", file=sys.stderr); sys.exit(1)
sys.path.insert(0, do["here"]); import fakes
fakes.analysis(out, json.loads(Path(do["truth"]).read_text())["repositories"][Path(repo).parts[-5].removeprefix("p-")], language); print("{}")
"""
VERYN = COMMON + """
if args == ["--version"]: print("veryn made up"); sys.exit()
print(json.dumps(told()), file=sys.stderr); mode = do.get("veryn", 4)
if mode == "slow": time.sleep(60)
if mode == "deaf":
    import signal; signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(60)
if mode == "child": print(subprocess.Popen(["/bin/sleep", "50"], stdout=subprocess.DEVNULL).pid, file=sys.stderr); mode = 0
if mode == "touch": Path("README.md").write_text("changed"); mode = 0
Path(args[args.index("--view") + 1]).write_text("<!doctype html>"); print("{}"); sys.exit(mode)
"""
CLAUDE = COMMON + """
if args == ["--version"]: print("2.1.356 (Claude Code)"); sys.exit()
queue = do.get("claude", []); mode = queue.pop(0) if queue else "ok"; (home / "modes.json").write_text(json.dumps(do))
with open(home / "calls.jsonl", "a") as f: f.write(json.dumps({"mode": mode, "cwd": os.getcwd(), "args": args, "env": dict(os.environ), "skills_there": sorted(p.name for p in Path(".claude/skills").iterdir()), "repo_there": Path("repo/.git").is_dir()}) + chr(10))
own = "archify-pr" if Path(".claude/skills/archify-pr").exists() else "veryn"
def say(**row): print(json.dumps(row), flush=True)
start = {"type": "system", "subtype": "init", "model": "made-up-model", "skills": [own, "other"], "plugins": [], "mcp_servers": [], "memory_paths": None}
start.update({"wrong-skill": {"skills": ["other"]}, "plugin": {"plugins": [{"name": "x"}]}, "mcp": {"mcp_servers": [{"name": "x"}]}, "wrong-model": {"model": "another"}}.get(mode, {}))
usage = lambda n: {"input_tokens": n, "output_tokens": 2 * n, "cache_read_input_tokens": 3 * n, "cache_creation_input_tokens": 4 * n}
if mode == "signed-out": say(type="result", subtype="success", is_error=True, result="Not logged in. Please run /login", permission_denials=[]); sys.exit(1)
if mode == "silent": print("no such option", file=sys.stderr); sys.exit(1)
say(**start)
if mode == "limit": say(type="result", subtype="success", is_error=True, result="You have hit your weekly limit", permission_denials=[]); sys.exit(1)
print("not json"); print("[1]")
for i, n in (("a", 1), ("a", 10), ("b", 100)): say(type="assistant", message={"id": i, "model": "made-up-model", "usage": usage(n), "content": []})
say(type="assistant", message={"id": "c", "model": "made-up-model", "content": []})
if mode == "slow": time.sleep(60)
if mode == "cut": sys.exit(0)
denied = {"denied-own": "cd repo && veryn check main" if own == "veryn" else "node .claude/skills/archify-pr/bin/archify-pr.mjs pr build", "denied-attach": "node .claude/skills/archify-pr/bin/archify-pr.mjs pr attach x", "denied-other": "curl x"}.get(mode)
end = {"budget": {"subtype": "error_max_budget_usd", "is_error": True}, "turns": {"subtype": "error_max_turns", "is_error": True}, "mentions": {"result": "I found a rate limit in the code, HTTP 429 and overloaded"}}.get(mode, {})
Path("out/result.md").write_text("x")
say(**{"type": "result", "subtype": "success", "is_error": False, "result": "done", "num_turns": 7, "total_cost_usd": 0.5, "permission_denials": [{"tool_name": "Bash", "tool_input": {"command": denied}}] if denied else [],
       "modelUsage": {"made-up-model": {"inputTokens": 5, "outputTokens": 6, "cacheReadInputTokens": 7, "cacheCreationInputTokens": 8}, "small-model": {"inputTokens": 50, "outputTokens": 60}}, **end})
"""


def commit(folder):
    """Puts everything that is in the folder into a commit and returns its name."""
    if not (folder / ".git").exists(): run.git("init", "-q", "--template=", cwd=folder)
    run.git("add", "-A", cwd=folder); run.git("-c", "user.name=x", "-c", "user.email=x@example.invalid", "-c", "commit.gpgsign=false", "commit", "-q", "--allow-empty", "-m", "made up", cwd=folder); return run.git("rev-parse", "HEAD", cwd=folder).strip()


class Kit(unittest.TestCase):
    """One folder with the pilot repositories, the programs and a config, made once. Each test makes its own plan."""

    @classmethod
    def setUpClass(cls):
        cls.box = Path(tempfile.mkdtemp(prefix="run-")).resolve(); cls.data = cls.box / "pilot"
        with contextlib.redirect_stdout(io.StringIO()): make_pilot.main([str(cls.data)]); truth.pilot(cls.data, cls.box / "known")
        cls.truth = json.loads((cls.data / "TRUTH.json").read_text())["repositories"]

    def setUp(self):
        run.FREE_BYTES = 0; self.home = Path(tempfile.mkdtemp(prefix="t-", dir=self.box)); programs = self.home / "programs"; programs.mkdir(); self.programs = programs
        for name, text in (("node", NODE), ("veryn", VERYN), ("claude", CLAUDE)): (programs / name).write_text(text.replace("PROGRAMS", str(programs))); (programs / name).chmod(0o755)
        skill = self.home / "skill"; skill.mkdir(); (skill / "SKILL.md").write_text("made up"); checkout = self.home / "checkout"
        for part in ("archify", "archify-pr"): (checkout / part / "bin").mkdir(parents=True); (checkout / part / "SKILL.md").write_text(part)
        (checkout / "archify/package.json").write_text('{"version": "3.4.0"}'); (checkout / "archify/bin/archify.mjs").write_text("// made up"); (checkout / ".gitignore").write_text("*.log\n"); shutil.copytree(self.box / "known", self.home / "known"); self.checkout = checkout
        self.config = {"schema": "h2h.config/0", "approved_by": "a test", "amendment_commit": "", "repository": str(self.home / "veryn"), "truth": str(self.home / "known"), "archify": {"checkout": str(checkout), "commit": commit(checkout), "version": "3.4.0", "not_run": {"go": "no Go here"}},
                       "veryn": {"program": str(programs / "veryn"), "sha256": run.digest(programs / "veryn"), "commit": "c" * 40, "skill": str(skill)}, "node": str(programs / "node"),
                       "claude": {"program": str(programs / "claude"), "version": "2.1.356", "model": "made-up-model", "effort": "high", "budget_usd": 10}}
        self.modes(); self.out = self.home / "runs"; self.register()

    def register(self, *more, without=(), listing=None):
        """An amendment that names all that the config uses, but for the things in without, and its commit in the config."""
        a, c = self.config["archify"], self.config["claude"]; listing = listing or self.data / "TRUTH.json"
        names = {**{n: run.digest(run.HERE / n) for n in run.SCRIPTS}, listing.name: run.digest(listing), "Archify": a["commit"], "Node": "v20.20.0", "Claude Code": c["version"], "the program of Claude Code": run.digest(c["program"]), "the model": c["model"]}
        page = self.home / "veryn" / run.REGISTRATION; page.parent.mkdir(parents=True, exist_ok=True); page.write_text("\n".join([*(f"| {n} | `{v}` |" for n, v in names.items() if n not in without), *more]) + "\n"); self.config["amendment_commit"] = commit(self.home / "veryn"); return names

    def modes(self, **more): (self.programs / "modes.json").write_text(json.dumps({"here": str(HERE), "truth": str(self.data / "TRUTH.json"), **more}))

    def call(self, function, *args, **kind):
        said = io.StringIO()
        with contextlib.redirect_stdout(said): got = function(*args, **kind)
        self.said = said.getvalue(); return got

    def prepare(self, kind="pilot", data=None, out=None, **change):
        config = json.loads(json.dumps(self.config))
        for path, value in change.items():
            *most, last = path.split("__"); place = config
            for p in most: place = place[p]
            place[last] = value
        (self.home / "config.json").write_text(json.dumps(config)); return self.call(run.prepare, kind, data or self.data, self.home / "config.json", out or self.out)

    def scored(self):
        """A list of pull requests in the form of PRS.json, made from the pilot, with their truth and an amendment that names them."""
        data = self.home / "scored"; (data / "prs").mkdir(parents=True); prs = []
        for name, t in self.truth.items():
            shutil.copytree(self.data / name, data / "prs" / f"p-{name}", symlinks=True)
            prs.append({"id": f"p-{name}", "base": t["base"], "head": t["head"], "paths": t["changed"], "languages": {"shop": ["ts", "py"], "wide": ["ts"], "clinic": ["java"]}[name], "url": "https://example.invalid/1"})
        (data / "PRS.json").write_text(json.dumps({"prs": prs})); known = self.home / "scored-known"; known.mkdir(); self.config["truth"] = str(known)
        for name in self.truth: (known / f"p-{name}.json").write_text(json.dumps({**json.loads((self.box / f"known/{name}.json").read_text()), "id": f"p-{name}"}))
        truth.seal(known); self.register(listing=data / "PRS.json"); return data

    def fresh(self):
        """The same plan without any run. Making a new plan for each case would start thirty programs more."""
        if not self.out.exists(): self.prepare()
        if (self.out / "runs").exists(): (self.out / "runs").rename(self.out / f"runs-{time.monotonic_ns()}")

    def first(self, arm):
        """The pull request whose run of this arm comes first in the plan."""
        return next(c["pr"] for c in json.loads((self.out / "PLAN.json").read_text())["cells"] if c["arm"] == arm)

    def go(self, arms, most=None): return self.call(run.go, self.out, arms, most)
    def record(self, pr, arm, name="1-1"): return json.loads((self.out / "runs" / pr / arm / name / "record.json").read_text())
    def calls(self, asked=False):
        """The sessions of Claude Code, those with the task or those that were asked for their instructions."""
        return [c for c in map(json.loads, (self.programs / "calls.jsonl").read_text().splitlines()) if (c["args"][1] == run.ASKED) is asked]


class Prepare(Kit):
    def test_refusals_leave_no_folder(self):
        self.register("9.9.9 and 2.1.35"); where = {"pilot": (self.data, self.config["truth"], self.config["amendment_commit"])}
        data = self.scored(); self.register("9.9.9 and 2.1.35", listing=data / "PRS.json"); where["plan"] = (data, self.config["truth"], self.config["amendment_commit"])
        for name, words, kind in (("nobody approved", "approved_by is empty", {"approved_by": "  "}), ("no amendment", "amendment_commit is missing", {"amendment_commit": ""}), ("short amendment", "amendment_commit is missing", {"amendment_commit": "abc123"}),
                                  ("other schema", "another schema", {"schema": "x"}), ("other veryn", "SHA-256 differs", {"veryn__sha256": "0" * 64}), ("other Archify", "has version 3.4.0", {"archify__version": "3.4.1"}), ("other Claude Code", "not version 9.9.9", {"claude__version": "9.9.9"}),
                                  ("half a version", "not version 2.1.35", {"claude__version": "2.1.35"}), ("no amendment of this name", "git show failed", {"amendment_commit": "a" * 40})):
            for what in ("pilot", "plan"):
                with self.subTest(f"{name}, {what}"), self.assertRaises(run.Stop) as stop: self.prepare(what, where[what][0], **{"truth": where[what][1], "amendment_commit": where[what][2], **kind})
                self.assertIn(words, str(stop.exception)); self.assertFalse(self.out.exists())

    def test_refuses_when_a_file_that_has_to_be_frozen_is_missing(self):
        scripts = run.SCRIPTS; run.SCRIPTS = (*scripts, "not-there.py")
        try:
            for what in ("pilot", "plan"):
                with self.subTest(what), self.assertRaises(run.Stop) as stop: self.prepare(what)
                self.assertIn("not-there.py is missing", str(stop.exception)); self.assertFalse(self.out.exists())
        finally: run.SCRIPTS = scripts

    def test_the_hash_of_a_folder_leaves_out_what_python_writes_by_itself(self):
        folder = self.home / "some"; (folder / "__pycache__").mkdir(parents=True); (folder / "a.py").write_text("1"); before = run.digest(folder); (folder / "__pycache__/a.pyc").write_text("x"); self.assertEqual(run.digest(folder), before)
        (folder / "b.py").write_text("1"); self.assertNotEqual(run.digest(folder), before)

    def test_never_writes_into_a_folder_that_exists(self):
        self.out.mkdir()
        with self.assertRaises(run.Stop) as stop: self.prepare()
        self.assertIn("exists already", str(stop.exception)); self.assertEqual(list(self.out.iterdir()), [])

    def test_no_run_starts_while_the_disk_is_nearly_full(self):
        real, run.FREE_BYTES = shutil.disk_usage, FREE; self.assertEqual(FREE, 12 * 2**30)
        def disk(*free): left = list(free); shutil.disk_usage = lambda folder: real(folder)._replace(free=left.pop(0) if len(left) > 1 else left[0])
        def refused(call, *args):
            with self.assertRaises(run.Stop) as stop: call(*args)
            self.assertIn("less than 12 GB of the disk are free", str(stop.exception))
        try:
            disk(FREE - 1); refused(self.prepare); self.assertFalse(self.out.exists()); disk(FREE); self.prepare(); disk(FREE - 1); refused(self.go, ["V0"]); self.assertFalse((self.out / "runs").exists())
            disk(FREE, FREE - 1); refused(self.go, ["V0"]); self.assertEqual(len(list(self.out.glob("runs/*/V0/*/record.json"))), 1)  # it looks before each run
        finally: shutil.disk_usage = real

    def test_refuses_a_place_where_a_session_reads_the_files_of_somebody_else(self):
        for name in run.FOREIGN:
            with self.subTest(name):
                above = self.home / f"above-{name}"; (above / "x").mkdir(parents=True); (above / name).mkdir() if name in (".claude", ".git") else (above / name).write_text("x")
                with self.assertRaises(run.Stop) as stop: self.prepare(out=above / "x" / "runs")
                self.assertIn(str(above / name), str(stop.exception)); self.assertFalse((above / "x/runs").exists())
        inside = self.home / "p/.git/x"; inside.mkdir(parents=True)
        with self.assertRaises(run.Stop): self.prepare(out=inside / "runs")

    def test_the_repositories_have_to_be_the_ones_of_the_list(self):
        def other_branch(repo): subprocess.run(["git", "update-ref", "refs/heads/main", "pr"], cwd=repo, check=True)
        def dirty(repo): (repo / "new.txt").write_text("x")
        def remote(repo): subprocess.run(["git", "remote", "add", "origin", "https://example.invalid/x"], cwd=repo, check=True)
        for change, words in ((other_branch, "not the commit in the list"), (dirty, "not clean"), (remote, "has a remote")):
            with self.subTest(change.__name__):
                data = self.home / change.__name__; shutil.copytree(self.data, data, symlinks=True); change(data / "shop")
                with self.assertRaises(run.Stop) as stop: self.prepare(data=data, out=self.home / f"o-{change.__name__}")
                self.assertIn(words, str(stop.exception))

    def test_the_pilot_makes_one_run_of_each_arm_and_says_that_it_is_not_scored(self):
        plan = self.prepare(); self.assertEqual(sorted((c["pr"], c["arm"], c["run"]) for c in plan["cells"]), sorted((p, a, 1) for p in self.truth for a in run.ARMS))
        self.assertFalse(plan["scored"]); self.assertIn("NOT scored", self.said); self.assertEqual(plan["settings"]["git"], run.said(run.real_git(), "--version")); self.assertEqual({p["id"]: p["languages"] for p in plan["prs"]}["shop"], ["ts", "py"])

    def test_the_scored_plan_has_all_runs_and_takes_turns(self):
        plan = self.prepare("plan", self.scored()); self.assertTrue(plan["scored"]); order = [(c["run"], c["pr"], c["arm"]) for c in plan["cells"]]; self.assertEqual(len(order), len(set(order)))
        self.assertEqual({a: sum(x[2] == a for x in order) for a in run.ARMS}, {"A0": 15, "V0": 15, "A1": 9, "V1": 9})
        for one, two, runs in run.PAIRS:
            pairs = [(order[i], order[i + 1]) for i in range(0, len(order), 2) if order[i][2] in (one, two)]; self.assertTrue(all(a[:2] == b[:2] and {a[2], b[2]} == {one, two} for a, b in pairs))
            first = {a[:2]: a[2] for a, _ in pairs}
            for n in range(1, runs + 1): self.assertEqual({first[(n, f"p-{p}")] for p in self.truth}, {one, two})  # another arm goes first in the next pull request
            for p in self.truth: self.assertTrue(all(first[(n, f"p-{p}")] != first[(n + 1, f"p-{p}")] for n in range(1, runs)))  # and in the next run

    def test_go_refuses_when_anything_was_changed(self):
        plan = self.prepare(); self.assertEqual(set(plan["frozen"]) - set(run.SCRIPTS), {"tools/archify", "tools/archify-pr", "tools/veryn-program", "tools/veryn", "node", "claude", "git", "TRUTH.json", "truth"})
        for name, path in (("tools/archify", self.out / "tools/archify/bin/archify.mjs"), ("tools/veryn-program", self.out / "tools/veryn-program"), ("tools/veryn", self.out / "tools/veryn/SKILL.md"), ("claude", self.programs / "claude"), ("node", self.programs / "node"), ("truth", self.home / "known/SHA256.txt")):
            with self.subTest(name):
                before = path.read_bytes(); path.write_bytes(before + b"\n# x")
                with self.assertRaises(run.Stop) as stop: self.go(["V0"])
                self.assertIn(f"changed since the plan was written: {name}.", str(stop.exception)); path.write_bytes(before)
        self.assertFalse((self.out / "runs").exists()); self.assertEqual(self.go(["V0"]), 0)

    def test_the_checkout_of_archify_is_the_commit_and_nothing_else(self):
        for name, words in (("a file that Git ignores", "x.log"), ("a new file", "new.txt"), ("a changed file", "archify/SKILL.md")):
            with self.subTest(name):
                path = self.checkout / words; before = path.read_bytes() if path.exists() else None; path.write_text("changed")
                with self.assertRaises(run.Stop) as stop: self.prepare()
                self.assertIn("a file in it was changed", str(stop.exception)); self.assertFalse(self.out.exists()); path.write_bytes(before) if before else path.rename(self.home / Path(words).name)
        (self.checkout / "more.txt").write_text("x"); commit(self.checkout)
        with self.assertRaises(run.Stop) as stop: self.prepare()
        self.assertIn(f"is not commit {self.config['archify']['commit']}", str(stop.exception)); run.git("checkout", "-q", "--detach", self.config["archify"]["commit"], cwd=self.checkout); self.prepare()


class Registered(Kit):
    """What the amendment has to name, and the truth that has to be there."""

    def refused(self, *words):
        with self.assertRaises(run.Stop) as stop: self.prepare()
        for w in words: self.assertIn(w, str(stop.exception))
        self.assertFalse(self.out.exists()); return str(stop.exception)

    def test_each_thing_that_is_used_has_to_be_named(self):
        names = self.register(); self.assertEqual(len(names), len(run.SCRIPTS) + 6); self.assertEqual(len(set(names.values())), len(names)); listing = self.data / "TRUTH.json"; run.registered(self.config, listing)
        for name, value in names.items():
            with self.subTest(name):
                self.register(without=(name,))
                with self.assertRaises(run.Stop) as stop: run.registered(self.config, listing)
                self.assertEqual(str(stop.exception), f"the amendment does not name this: {name} {value}")
        self.register(without=("Node", "the model")); self.refused("Node v20.20.0, the model made-up-model")

    def test_a_part_of_a_word_does_not_count(self):
        listing = self.data / "TRUTH.json"
        for what, value in (("version", "2.1.35"), ("version", "1.356"), ("version", "2.1.356.1"), ("model", "made-up"), ("model", "up-model"), ("model", "")):
            with self.subTest(value):
                config = json.loads(json.dumps(self.config)); config["claude"][what] = value
                with self.assertRaises(run.Stop): run.registered(config, listing)
        self.register("made-up-model-2, 2.1.3561 and 2.1.356.7", without=("the model", "Claude Code"))
        with self.assertRaises(run.Stop) as stop: run.registered(self.config, listing)
        self.assertEqual(str(stop.exception), "the amendment does not name this: Claude Code 2.1.356, the model made-up-model")
        self.register("We use made-up-model, in 2.1.356.", without=("the model", "Claude Code")); run.registered(self.config, listing)
        (self.programs / "node").write_text("#!/bin/sh\n"); self.refused("Node without a version")

    def test_the_text_comes_from_the_commit_and_not_from_the_disk(self):
        page = self.home / "veryn" / run.REGISTRATION; whole = page.read_text(); page.write_text("nothing"); self.prepare(); self.out = self.home / "second"
        page.write_text("nothing"); self.config["amendment_commit"] = commit(self.home / "veryn"); page.write_text(whole); self.refused("run.py")

    def test_the_rows_that_hashes_prints_are_the_ones_that_are_asked_for(self):
        self.call(run.main, ["hashes"]); self.assertEqual(self.said.splitlines(), [f"| `{n}` | `{run.digest(HERE / n)}` |" for n in run.SCRIPTS]); rows = self.said; self.register(rows, without=run.SCRIPTS); self.prepare()

    def test_without_a_truth_nothing_starts(self):
        known = Path(self.config["truth"]); shop = known / "shop.json"; doc = json.loads(shop.read_text()); shop.write_text(shop.read_text() + "\n"); self.refused("shop.json is not the file that truth.py wrote")
        for key in ("base", "head"): shop.write_text(json.dumps({**doc, key: "0" * 40})); truth.seal(known); self.refused("shop: the truth is about other commits")
        shop.rename(self.home / "away.json"); self.refused("shop: there is no truth yet"); known.rename(self.home / "away"); self.refused("shop: there is no truth yet")

    def test_the_compiler_of_the_truth_has_to_be_named_too(self):
        known = Path(self.config["truth"]); wide = known / "wide.json"; wide.write_text(json.dumps({**json.loads(wide.read_text()), "judges": ["Bun 1", f"TypeScript 9, typescript.js with SHA-256 {'e' * 64}"]})); truth.seal(known)
        self.refused("wide: the amendment does not name this judge: TypeScript 9"); self.register("e" * 64); self.prepare()

    def test_only_the_first_pass_of_the_judges_is_the_truth(self):
        """The amendment names both compilers, so their hashes alone would let the second pass through, in which they are exchanged."""
        known = self.home / "passes"; known.mkdir(); old, new = (f"TypeScript {v}, typescript.js with SHA-256 {h * 64}" for v, h in (("5.8.3", "a"), ("6.0.3", "b"))); rows = [{"id": n, "base": "1" * 40, "head": "2" * 40} for n in run.COMPILERS]
        def judged(**other):
            for r in rows: (known / f"{r['id']}.json").write_text(json.dumps({**r, "judges": [other.get(r["id"][:2], old if r["id"] == "p1-documenso" else new), "Bun 1", "judge_java.py"]}))
            truth.seal(known); run.settled(known, rows, "a" * 64 + " " + "b" * 64)
        self.assertEqual([r["id"] for r in rows], [r["id"] for r in json.loads((HERE / "repositories.json").read_text())["rows"]]); judged()
        for name, other in (("p1", new), ("p2", old), ("p6", old), ("p2", new.replace("6.0.3", "6.0.30"))):
            with self.subTest(name), self.assertRaises(run.Stop) as stop: judged(**{name: other})
            self.assertIn(": the truth has to come from TypeScript ", str(stop.exception)); self.assertTrue(str(stop.exception).startswith(name))


class Alone(Kit):
    """The two arms without a model."""

    @unittest.skipUnless(MAC, "needs sandbox-exec")
    def test_both_tools_get_the_same_closed_environment(self):
        with socket.create_server(("127.0.0.1", 0)) as server:
            self.modes(port=server.getsockname()[1]); os.environ["ANTHROPIC_API_KEY"] = os.environ["GITHUB_TOKEN"] = "secret"
            try: self.prepare(); self.assertEqual(self.go(["A0", "V0"]), 0)
            finally: del os.environ["ANTHROPIC_API_KEY"], os.environ["GITHUB_TOKEN"]
        seen = {}
        for arm, file, side in (("A0", "ts.stderr", "A"), ("V0", "veryn.stderr", "V")):
            folder = self.out / "runs/shop" / arm / "1-1"; told = json.loads((folder / file).read_text().splitlines()[0]); seen[arm] = told
            self.assertEqual((told["wrote"], told["net"], told["git_errors"]), ("Operation not permitted", "Operation not permitted", "")); self.assertEqual(told["git"], [self.truth["shop"]["base"], self.truth["shop"]["head"]])
            self.assertEqual(told["cwd"], str(folder / "desk/repo")); self.assertEqual(told["env"]["HOME"], str(folder / "home")); self.assertNotIn("secret", json.dumps(told["env"]))
            self.assertEqual(told["env"]["PATH"].split(":"), [str(self.out / f"tools/bin-{side}"), str(Path(run.real_git()).parent), "/usr/bin", "/bin"]); self.assertEqual(os.path.realpath(told["which_git"]), run.real_git())
        self.assertEqual({k for k in seen["A0"]["env"]}, {k for k in seen["V0"]["env"]}); self.assertFalse((self.programs / "outside.txt").exists())
        args = seen["A0"]["args"]; self.assertEqual([args[args.index(k) + 1] for k in ("--base", "--head", "--language", "--locale")], [self.truth["shop"]["base"], self.truth["shop"]["head"], "ts", "en"]); self.assertEqual(seen["V0"]["args"][:3], ["check", "main", "--json"])

    def test_answers_of_veryn_and_its_failure(self):
        for exit, outcome in ((0, "ok"), (3, "ok"), (4, "ok"), (1, "failed"), (2, "failed"), (64, "failed")):
            with self.subTest(exit): self.modes(veryn=exit); self.fresh(); self.go(["V0"], 1); r = self.record(self.first("V0"), "V0"); self.assertEqual((r["outcome"], r["exit"], r["scored"]), (outcome, exit, False)); self.assertEqual(bool(r["reason"]), outcome == "failed")

    def test_one_run_of_the_analysis_for_each_language(self):
        self.modes(py="diagnosed"); self.prepare(archify__not_run={"ts": "no TypeScript here"}); self.go(["A0"]); r = self.record("shop", "A0")
        self.assertEqual([(p["language"], p["outcome"], p["reason"]) for p in r["parts"]], [("ts", "not-run", "no TypeScript here"), ("py", "failed", "too-large: more than allowed")]); self.assertEqual(r["outcome"], "failed")
        self.assertFalse((self.out / "runs/shop/A0/1-1/ts.stderr").exists()); wide = self.record("wide", "A0"); self.assertEqual((wide["outcome"], wide["seconds"]), ("not-run", 0)); self.assertIn("no TypeScript here", wide["reason"])
        clinic = self.record("clinic", "A0"); self.assertEqual((clinic["outcome"], [p["language"] for p in clinic["parts"]]), ("ok", ["java"])); self.assertTrue(json.loads((self.out / "runs/clinic/A0/1-1/desk/out/java/analysis/raw-facts.json").read_text())["imports"])

    def test_the_question_without_a_language_is_asked_only_in_the_pilot_and_counts_nowhere(self):
        self.prepare(); self.go(["A0"]); r = self.record("shop", "A0"); more = r["without_language"]; self.assertEqual((more["outcome"], more["exit"], more["reason"]), ("failed", 2, "extract/adapter-ambiguous: More than one language adapter matches"))
        self.assertEqual((r["outcome"], r["reason"], [p["language"] for p in r["parts"]]), ("ok", "", ["ts", "py"])); self.assertAlmostEqual(r["seconds"], sum(p["seconds"] for p in r["parts"]), 2); self.assertNotIn("--language", json.loads((self.out / "runs/shop/A0/1-1/no-language.stderr").read_text().splitlines()[0])["args"])
        for one in ("wide", "clinic"): self.assertNotIn("without_language", self.record(one, "A0"))
        self.out = self.home / "scored-runs"; self.prepare("plan", self.scored()); self.go(["A0"], 3); self.assertEqual([p["language"] for p in self.record("p-shop", "A0")["parts"]], ["ts", "py"]); self.assertNotIn("without_language", self.record("p-shop", "A0"))

    def test_one_language_that_works_is_a_result_and_the_other_one_is_named(self):
        # Also when the language that fails is the first one of the change.
        for bad, good in (("py", "ts"), ("ts", "py")):
            with self.subTest(bad):
                self.modes(**{bad: "broken"}); self.fresh(); self.go(["A0"]); r = self.record("shop", "A0"); self.assertEqual([p["language"] for p in r["parts"]], ["ts", "py"]); self.assertEqual(r["outcome"], "ok")
                self.assertIn(f"{bad}: ", r["reason"]); self.assertIn("something broke", r["reason"]); self.assertNotIn(f"{good}:", r["reason"])
                self.assertTrue((self.out / f"runs/shop/A0/1-1/desk/out/{good}/analysis/raw-facts.json").is_file()); self.assertAlmostEqual(r["seconds"], sum(p["seconds"] for p in r["parts"]), 2)

    def test_a_timeout_is_a_result_and_is_not_repeated(self):
        limit, grace = run.LIMIT, run.GRACE; run.LIMIT, run.GRACE = 4, 0.5  # Python starts slowly on a busy machine
        try:
            for mode in ("slow", "deaf"):
                with self.subTest(mode):
                    self.modes(veryn=mode); self.fresh(); start = time.monotonic(); self.go(["V0"], 1); self.assertLess(time.monotonic() - start, 30); pr = self.first("V0")
                    r = self.record(pr, "V0"); self.assertEqual((r["outcome"], r["timeout"]), ("timeout", True)); self.assertEqual(r["exit"], -15 if mode == "slow" else -9); self.assertTrue(run.finished(run.records(self.out, {"pr": pr, "arm": "V0", "run": 1})))
        finally: run.LIMIT, run.GRACE = limit, grace

    def test_nothing_that_a_command_started_stays_alive(self):
        """Asks for the one process that the made-up program names, because other copies of this test may run beside this one."""
        self.modes(veryn="child"); self.prepare(); self.go(["V0"], 1); child = int((self.out / "runs" / self.first("V0") / "V0/1-1/veryn.stderr").read_text().splitlines()[1]); until = time.monotonic() + 5
        while time.monotonic() < until:
            try: os.kill(child, 0)
            except ProcessLookupError: return
            time.sleep(.05)
        os.kill(child, 9); self.fail("the process that the command started is still alive")

    def test_a_tool_that_changes_the_repository_is_noted(self):
        self.modes(veryn="touch"); self.prepare(); self.go(["V0"], 1); pr = self.first("V0"); self.assertTrue(self.record(pr, "V0")["repo_changed"])
        self.modes(); self.go(["V0"]); other = next(p for p in self.truth if p != pr); self.assertFalse(self.record(other, "V0")["repo_changed"])


class Agent(Kit):
    """The two arms with Claude Code, here a made-up program."""

    def test_both_skills_get_the_same_task_and_the_same_limits(self):
        os.environ["ANTHROPIC_API_KEY"] = "secret"
        try: self.prepare(); self.assertEqual(self.go(["A1", "V1"]), 0)
        finally: del os.environ["ANTHROPIC_API_KEY"]
        by = {("A1" if "archify" in c["skills_there"] else "V1"): c for c in self.calls() if "/shop/" in c["cwd"]}; a, v = by["A1"], by["V1"]
        self.assertEqual((a["skills_there"], v["skills_there"], a["repo_there"], v["repo_there"]), (["archify", "archify-pr"], ["veryn"], True, True))
        lines = [c["args"][1].splitlines() for c in (a, v)]; self.assertEqual([x for x, y in zip(*lines) if x != y], [run.SKILL["A1"][1]]); self.assertEqual(len(lines[0]), len(lines[1])); self.assertNotIn("{skill}", v["args"][1])
        cut = lambda c: c["args"][2:c["args"].index("--allowedTools")]; self.assertEqual(cut(a), cut(v)); self.assertEqual(set(a["env"]), set(v["env"])); self.assertNotIn("secret", json.dumps([a["env"], v["env"]]))
        for c in (a, v):
            text = " ".join(c["args"]); self.assertNotIn("dangerously", text); self.assertNotIn("bypass", text); self.assertEqual(c["args"][c["args"].index("--setting-sources") + 1], "project"); self.assertIn("--strict-mcp-config", c["args"])
            allow, never = c["args"][c["args"].index("--allowedTools") + 1:], c["args"][c["args"].index("--disallowedTools") + 1:c["args"].index("--allowedTools")]
            self.assertFalse({"Bash", "Bash(*)", "Read", "Write", "Edit", "WebFetch"} & set(allow)); self.assertTrue({"WebFetch", "WebSearch", "Bash(gh *)", "Bash(git push *)", "Bash(* pr attach *)"} <= set(never))
            self.assertTrue(all(x == "Skill" or re.fullmatch(r"Bash\((?:veryn \*|node \S*\.claude/skills/archify(?:-pr)?/bin/\*)\)", x) for x in allow), allow); self.assertEqual(c["env"]["ARCHIFY_GH"], "/usr/bin/false"); self.assertEqual(c["cwd"], c["env"].get("PWD", c["cwd"]))
        r = self.record("shop", "A1"); self.assertEqual((r["outcome"], r["session"]["turns"], r["session"]["cost_usd"]), ("ok", 7, .5)); self.assertEqual({k: r["session"]["tokens"][k] for k in run.FIELDS}, {"input": 55, "output": 66, "cache_read": 7, "cache_write": 8}); self.assertTrue(r["session"]["tokens"]["complete"])

    def test_the_pilot_asks_one_session_of_each_arm_for_its_instructions(self):
        self.prepare(); self.go(["A1", "V1"]); asked = self.calls(asked=True); self.assertEqual(len(asked), 2); self.assertEqual(len(self.calls()), 6); one = json.loads((self.out / "PLAN.json").read_text())["prs"][0]["id"]
        for call in asked:
            task = next(c for c in self.calls() if c["cwd"] == call["cwd"]); self.assertEqual(call["args"][2:], task["args"][2:]); self.assertEqual(call["env"], task["env"]); self.assertIn(f"/{one}/", call["cwd"])
        for arm in ("A1", "V1"):
            r = self.record(one, arm); self.assertEqual((r["outcome"], r["told"]["outcome"], r["told"]["session"]["answer"]), ("ok", "ok", "done")); self.assertEqual([p for p in self.truth if "told" in self.record(p, arm)], [one])
        self.out = self.home / "scored-runs"; self.prepare("plan", self.scored()); self.go(["A1", "V1"], 2); self.assertEqual(len(self.calls(asked=True)), 2); self.assertEqual(len(self.calls()), 8)

    def ends(self, *queue, arms=("V1",)):
        """What becomes of one run when the program behaves like this, one word for each attempt."""
        self.modes(claude=list(queue)); self.fresh(); code = self.go(list(arms), len(queue)); return code, run.records(self.out, {"pr": self.first(arms[0]), "arm": arms[0], "run": 1})

    def test_what_a_result_is_and_what_is_made_again(self):
        for mode, outcome, words in (("ok", "ok", ""), ("mentions", "ok", ""), ("denied-other", "ok", ""), ("denied-attach", "ok", ""), ("budget", "budget", "10 USD"), ("wrong-skill", "void", "was not loaded"), ("plugin", "void", "plugins were loaded"), ("mcp", "void", "MCP servers"), ("wrong-model", "void", "another model"),
                                     ("denied-own", "void", "command of the tool itself was denied"), ("cut", "void", "without a final event"), ("silent", "void", "no such option"), ("turns", "void", "error_max_turns"), ("signed-out", "refused", "Not logged in"), ("limit", "refused", "weekly limit")):
            with self.subTest(mode):
                code, rows = self.ends(mode); self.assertEqual([r["outcome"] for r in rows], [outcome]); self.assertIn(words, rows[0]["reason"]); self.assertEqual(bool(rows[0]["reason"]), outcome != "ok"); self.assertEqual(code, 5 if outcome == "refused" else 0); self.assertEqual(run.finished(rows), outcome in ("ok", "budget"))

    def test_a_denied_command_of_the_other_tool_is_seen_too(self): self.assertEqual([r["outcome"] for r in self.ends("denied-own", arms=("A1",))[1]], ["void"])

    def test_our_own_fault_is_repeated_twice_and_then_it_stays(self):
        self.modes(claude=["mcp", "ok"]); self.prepare(); self.go(["V1"], 2); pr = Path(self.calls()[0]["cwd"]).parts[-4]; self.assertEqual([r["outcome"] for r in run.records(self.out, {"pr": pr, "arm": "V1", "run": 1})], ["void", "ok"])
        self.modes(claude=["mcp"] * 9); self.out = self.home / "second"; self.prepare(); self.go(["V1"]); self.assertEqual([len(run.records(self.out, {"pr": p, "arm": "V1", "run": 1})) for p in self.truth], [3, 3, 3])

    def test_a_refusal_stops_everything_and_never_counts_against_the_tool(self):
        self.modes(claude=["signed-out"]); self.prepare(); self.assertEqual(self.go(["A1", "V1"]), 5); self.assertEqual(len(self.calls()), 1); self.assertIn("does not count", self.said)
        self.modes(claude=["limit"] * 11); [self.go(["A1", "V1"]) for _ in range(11)]; self.assertEqual(self.go(["A1", "V1"]), 0); first = json.loads((self.out / "PLAN.json").read_text())["cells"]; cell = next(c for c in first if c["arm"] in ("A1", "V1"))
        rows = run.records(self.out, cell); self.assertEqual([r["attempt"] for r in rows], list(range(1, 14))); self.assertEqual([r["outcome"] for r in rows], ["refused"] * 12 + ["ok"])  # attempt 10 comes after attempt 9

    def test_a_session_that_is_stopped_keeps_what_it_used(self):
        limit, run.LIMIT = run.LIMIT, 4
        try: _, rows = self.ends("slow")
        finally: run.LIMIT = limit
        self.assertEqual(rows[0]["outcome"], "timeout"); t = rows[0]["session"]["tokens"]; self.assertFalse(t["complete"]); self.assertEqual({k: t[k] for k in run.FIELDS}, {"input": 110, "output": 220, "cache_read": 330, "cache_write": 440})  # each message once, its last state


class Going(Kit):
    def test_only_what_is_missing_is_done(self):
        self.prepare(); self.go(["V0"], 1); self.assertIn("as many runs as you asked for", self.said); self.go(["V0"]); self.assertEqual(self.said.count("V0 run 1"), 2); self.go(["V0"]); self.assertEqual(self.said, "nothing is missing for V0\n")
        self.assertEqual(self.call(run.state, self.out), 9); self.assertIn("V0 veryn, no model: 3 of 3 done, 3 ok, 3 attempts", self.said); self.assertIn("A0 Archify Code Analysis, no model: 0 of 3 done, 0 attempts", self.said)

    def test_an_interrupted_run_is_not_written_over(self):
        self.prepare(); folder = self.out / "runs" / self.first("V0") / "V0/1-1"; folder.mkdir(parents=True); (folder / "x").write_text("half")
        with self.assertRaises(run.Stop) as stop: self.go(["V0"])
        self.assertIn("was interrupted", str(stop.exception)); self.assertEqual([p.name for p in folder.iterdir()], ["x"])

    def test_two_people_cannot_run_at_the_same_time(self):
        import fcntl
        self.prepare()
        with open(self.out / "LOCK", "a") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX)
            with self.assertRaises(run.Stop) as stop: self.go(["V0"])
        self.assertIn("somebody else", str(stop.exception))

    def test_an_unknown_arm_is_refused(self):
        self.prepare()
        with self.assertRaises(run.Stop): self.call(run.main, ["go", str(self.out), "--arms", "V0,X9"])
        self.assertFalse((self.out / "runs").exists())


if __name__ == "__main__": unittest.main()
