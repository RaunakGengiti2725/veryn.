#!/usr/bin/env python3
"""Find out which files really import the changed files, without any code of the two tools that are compared.

    python3 -I truth.py judge <folder of fetch_prs.py or make_pilot.py> <new folder> --typescript <typescript.js> [--typescript <id>=<typescript.js>]
    python3 -I truth.py pilot <folder of make_pilot.py> <new folder>    writes what the generator knows, in the same form
    python3 -I truth.py sample <that folder> <id> [--count 20]          picks imports that somebody checks by hand

judge makes a copy of each side of each change, links the packages of a workspace as an installation would, and asks the programs
in judges/. They have no network and can write only into their own folder, enforced by the system (macOS). The result is one
<id>.json for each change and SHA256.txt. It has to exist before anybody reads an output of a tool.

For each side (base, head):
  files     every file of this side, so that an importer that does not exist can be seen
  changed   the files of the change that exist on this side
  read      the files that a judge read. A file with a syntax error is in errors too, and nothing about it is judged
  imports   [from, to, [[first line, last line], ...]], what the judges agree on, for targets that changed
  disputed  [from, to, [[line, name in the statement, answer of the first judge, answer of the second], ...]]
  beside    [from, to, [line, ...], [what it is, ...]], a use of the target without an import statement that names it
  graph     [from, to], every import that the judges agree on, for all targets
A pair of files is in one list only: agreed goes before disputed, and disputed before beside."""
import argparse, json, os, random, re, shutil, subprocess, sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from fetch_prs import Stop, git  # noqa: E402
import run  # noqa: E402

SIDES = ("base", "head")
SEED = 20261224  # for the sample that is checked by hand, written down in RUBRIC.md before the runs
COLUMNS = ("from", "first", "last", "at", "form", "spec", "status", "to", "config", "second")
DECLARATION = re.compile(r"\.d\.([cm]?ts|[\w-]+\.ts)$")  # Bun never loads one, so only the compiler can say where such an import leads
PLAIN = {"other:mock": "mock", "other:resolve": "require.resolve", "other:url": "new URL", "other:augment": "module augmentation",
         "other:same-package": "same package", "other:package": "import of the whole package", "other:qualified": "full name in the code"}


def rows_of(path):
    out = []
    for line in path.read_text("utf-8").splitlines():
        if not line.strip(): continue
        cells = line.split("\t"); row = dict(zip(COLUMNS, cells + [""] * (len(COLUMNS) - len(cells))))
        out.append({**row, **{k: int(row[k]) for k in ("first", "last", "at")}})
    return out


def answers(row, judges):
    """Where the judges say that a statement leads: (agreed files, disputed files, first answer, second answer)."""
    one = row["to"] if row["status"].startswith("file") and row["to"] else None
    if judges == 1: return ([], [one], one, None) if one and row["status"] == "file?" else ([one] if one else [], [], one, None)
    two = row["second"] if row["second"] not in ("", "-") else None
    if one and (one == two or DECLARATION.search(one)): return [one], [two] if two and two != one else [], one, two
    return [], [f for f in (one, two) if f], one, two


def settle(sources, changed):
    """The lists of one side. sources holds (rows, number of judges)."""
    agreed, disputed, beside = {}, {}, {}
    for rows, judges in sources:
        for r in rows:
            sure, unsure, one, two = answers(r, judges); what = PLAIN.get(r["form"])
            if what:
                for to in sorted({*sure, *unsure}): beside.setdefault((r["from"], to), {}).setdefault(what, set()).add(r["first"])
            if r["form"].startswith("other:"): continue
            for to in sure: agreed.setdefault((r["from"], to), set()).add((r["first"], r["last"]))
            for to in unsure: disputed.setdefault((r["from"], to), []).append([r["first"], r["spec"], one, two])
    into = lambda pairs: sorted(p for p in pairs if p[1] in changed and p[0] != p[1])
    return {"imports": [[*p, [list(s) for s in sorted(agreed[p])]] for p in into(agreed)],
            "disputed": [[*p, disputed[p]] for p in into(disputed) if p not in agreed],
            "beside": [[*p, sorted(set().union(*beside[p].values())), sorted(beside[p])] for p in into(beside) if p not in agreed and p not in disputed],
            "graph": sorted([a, b] for a, b in agreed if a != b)}


def steps(side):
    """Files that import a changed file, and files that reach one over one more file. A file of the change is in neither."""
    changed = set(side["changed"]); leads = lambda to: {a for a, b in side["graph"] if b in to}
    one = leads(changed) - changed
    return {"one_step": sorted(one), "two_steps": sorted(leads(one) - changed - one)}


def tracked(repo, commit): return [p for p in git("ls-tree", "-r", "--name-only", "-z", commit, cwd=repo).split("\0") if p]


def one_side(data, row, side, home, programs, typescript):
    """Asks all judges about one side in a copy of its own, because the links to packages are written into it."""
    desk = home / "desk"; (home / "rows").mkdir(parents=True); run.copy(data / row["folder"], desk); git("checkout", "-q", "-f", "--detach", row[side], cwd=desk)
    for name in ("home", "tmp"): (home / name).mkdir()
    env = {"HOME": str(home / "home"), "TMPDIR": str(home / "tmp"), "PATH": f"{Path(run.real_git()).parent}:/usr/bin:/bin", "LANG": "en_US.UTF-8", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1"}
    def ask(*command):
        done = subprocess.run([str(c) for c in run.offline([*command], home)], cwd=home, env=env, capture_output=True, text=True)
        if done.returncode: raise Stop(f"{row['id']}, {side}: {Path(str(command[-3])).name} failed: {(done.stderr or done.stdout).strip()[-400:]}")
        return done.stdout.strip()
    files, judges = tracked(desk, row[side]), HERE / "judges"
    ask(sys.executable, "-I", judges / "link.py", desk) if any(f.endswith("package.json") for f in files) else None
    ts, two, java = (home / "rows" / n for n in ("ts.tsv", "bun.tsv", "java.tsv"))
    ask(programs["node"], judges / "judge_ts.cjs", typescript, desk, ts); told = ask(programs["bun"], "--no-install", judges / "judge_bun.js", desk, ts, two); ask(sys.executable, "-I", judges / "judge_java.py", desk, java)
    seen = [json.loads(Path(f"{p}.read.json").read_text()) for p in (ts, java)]; changed = sorted(set(files) & set(row["paths"]))
    out = {"files": files, "changed": changed, "read": sorted({f for s in seen for f in s["read"]}), "errors": sorted({f for s in seen for f in s["errors"]}), **settle([(rows_of(two), 2), (rows_of(java), 1)], set(changed))}
    return out, [f"{seen[0]['program']}, typescript.js with SHA-256 {run.digest(typescript)}", told.split(":")[0], seen[1]["program"]]


def judge(data, out, typescript, programs):
    """Both sides of all changes, two at a time."""
    data, out = Path(data).resolve(), Path(out).resolve()
    if out.exists(): raise Stop(f"{out} exists already, name a new folder")
    kind = "pilot" if (data / "TRUTH.json").exists() else "plan"; rows = run.changes(kind, data); out.mkdir(); work = out / "work"
    own = {k: v for k, _, v in (t.partition("=") if "=" in t else ("", "", t) for t in typescript)}
    if "" not in own and any(r["id"] not in own for r in rows): raise Stop("name the TypeScript compiler of every change, or one for all")
    jobs = [(row, side) for row in rows for side in SIDES]
    with ThreadPoolExecutor(2) as pool:
        done = list(pool.map(lambda j: one_side(data, j[0], j[1], work / j[0]["id"] / j[1], programs, Path(own.get(j[0]["id"], own.get(""))).resolve()), jobs))
    for row in rows:
        two = {side: d for (r, side), (d, _) in zip(jobs, done) if r is row}; names = next(n for (r, _), (_, n) in zip(jobs, done) if r is row)
        write(out, row, two, names)
    seal(out)


def pilot(data, out):
    """The truth of the generator. It knows every file of both sides, so all of them count as read."""
    data, out = Path(data).resolve(), Path(out).resolve()
    if out.exists(): raise Stop(f"{out} exists already, name a new folder")
    known = json.loads((data / "TRUTH.json").read_text())["repositories"]; out.mkdir()
    for row in run.changes("pilot", data):
        two = {}
        for side in SIDES:
            files = tracked(data / row["folder"], row[side]); changed = sorted(set(files) & set(row["paths"])); mine = [r for r in known[row["id"]]["imports"] if r["side"] == side]
            made = lambda r, form, status="file": {"from": r["from"], "first": r["first"], "last": r["last"], "at": r["first"], "form": form, "spec": "", "status": status, "to": r["to"], "second": r["to"]}
            two[side] = {"files": files, "changed": changed, "read": files, "errors": [], **settle([([made(r, "import") for r in mine if r["kind"] == "import"], 2)], set(changed))}
            pairs = {(a, b) for a, b, _ in two[side]["imports"]}; way = {}
            for r in mine:
                if r["kind"] != "import" and r["to"] in changed and (r["from"], r["to"]) not in pairs and r["from"] != r["to"]: way.setdefault((r["from"], r["to"]), []).append(r)
            two[side]["beside"] = [[*p, sorted({r["first"] for r in way[p]}), sorted({{"passage": "package file on the way"}.get(r["kind"], r["kind"]) for r in way[p]})] for p in sorted(way)]
        write(out, row, two, ["make_pilot.py, which wrote the files"])
    seal(out)


def write(out, row, two, names):
    doc = {"schema": "h2h.truth/1", "id": row["id"], "base": row["base"], "head": row["head"], "judges": names, "sides": two, **steps(two["head"])}
    (out / f"{row['id']}.json").write_text(json.dumps(doc, separators=(",", ":")) + "\n")
    for side in SIDES: print(f"{row['id']} {side}: {len(two[side]['changed'])} changed files, {len(two[side]['imports'])} importers of them, {len(two[side]['disputed'])} disputed, {len(two[side]['beside'])} beside, {len(two[side]['read'])} files read, {len(two[side]['errors'])} with a syntax error")


def seal(out):
    """One line for each result. score.py refuses a truth that was changed afterwards."""
    (out / "SHA256.txt").write_text("".join(f"{run.digest(p)}  {p.name}\n" for p in sorted(out.glob("*.json"))))


def load(folder, name):
    """One truth, only if it still is the one that was written."""
    folder = Path(folder); path = folder / f"{name}.json"; listed = dict(reversed(l.split("  ")) for l in (folder / "SHA256.txt").read_text().splitlines())
    if listed.get(path.name) != run.digest(path): raise Stop(f"{path} is not the file that truth.py wrote")
    return json.loads(path.read_text())


def sample(folder, name, count=20):
    """Some of the imports that the judges found, in an order that nobody could choose."""
    doc = load(folder, name); rows = [[side, a, b, *spans[0]] for side in SIDES for a, b, spans in doc["sides"][side]["imports"]]
    return random.Random(SEED).sample(rows, min(count, len(rows)))


def main(argv=None):
    p = argparse.ArgumentParser(description="Find out which files really import the changed files."); s = p.add_subparsers(dest="what", required=True)
    q = s.add_parser("judge"); q.add_argument("data"); q.add_argument("folder"); q.add_argument("--typescript", action="append", required=True); q.add_argument("--node", default=shutil.which("node")); q.add_argument("--bun", default=shutil.which("bun"))
    q = s.add_parser("pilot"); q.add_argument("data"); q.add_argument("folder")
    q = s.add_parser("sample"); q.add_argument("folder"); q.add_argument("id"); q.add_argument("--count", type=int, default=20); a = p.parse_args(argv)
    if a.what == "sample": print("side\timporting file\tchanged file\tfirst line\tlast line\tright?"); return [print(*r, "", sep="\t") for r in sample(a.folder, a.id, a.count)]
    if a.what == "pilot": return pilot(a.data, a.folder)
    if not a.node or not a.bun: raise Stop("node and bun are needed")
    judge(a.data, a.folder, a.typescript, {"node": os.path.realpath(a.node), "bun": os.path.realpath(a.bun)})


if __name__ == "__main__":
    try: main()
    except Stop as why: sys.exit(f"stopped: {why}")
