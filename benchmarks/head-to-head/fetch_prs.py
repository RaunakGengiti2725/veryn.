#!/usr/bin/env python3
"""Choose and fetch the pull requests of the head-to-head. Needs network, only reads public repositories.

    python3 -I fetch_prs.py <new folder>

The rule below was fixed before anybody had seen a candidate. For each repository in repositories.json, start at the
parent of the pinned commit and walk the first-parent history back. Take the FIRST commit that is
  1. a merged pull request: the subject ends with "(#12)" or starts with "Merge pull request #12",
  2. not written by a bot,
  3. between 3 and 32 changed files, a rename counts as two,
  4. at least 2 changed source files that are no tests, in the language of that row,
  5. at most 4 MiB of changed files, both sides together.
32 files and 4 MiB are the limits of the pull request view in Archify's Code Analysis, so no row lies outside what
Archify reads. The test for "is a test" is Archify's own (pr/preflight.mjs, classifyPrFile). The pinned commits
themselves are left out because veryn was already tried on them.
A repository of our own held-out authorization set (B1) is not used. The reserve takes its place, once.

Writes prs/<id>/ (a repository with the branches main and pr, checked out at pr, without a remote), PRS.json, and
WALK.tsv with the reason for each commit that was passed over. Runs nothing from these repositories: no hook, no
submodule, no filter, no package manager. Sends no credentials."""
import argparse, datetime, hashlib, json, os, re, shutil, subprocess, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
FILES, SOURCES, BYTES = (3, 32), 2, 4 * 1024 * 1024
DEPTHS = (100, 400, 1600)
FREE_BYTES = 5_000_000_000
SOURCE = {"ts": r"\.(?:[cm]?[jt]s|[jt]sx)$", "py": r"\.py$", "go": r"\.go$", "rust": r"\.rs$", "java": r"\.java$"}
TEST = re.compile(r"(^|/)(?:test|tests|__tests__|spec|specs)(/|$)|[._-](?:test|spec)\.[^/]+$", re.I)
PULL = re.compile(r"^Merge pull request #(\d+)\b(?: from (\S+))?|\(#(\d+)\)\s*$")
BOT = re.compile(r"\[bot\]|(?<![a-z])bot(?![a-z])|dependabot|renovate|github-actions|crowdin|weblate|pre-commit-ci|snyk", re.I)
B1 = ("https://raw.githubusercontent.com/avduarte333/Absentia/80e30361ebe3d6a779886ecb42a8ecbe7e75a561/data/authz_instances.jsonl",
      "c630f6c4b2b576ac893797a5d3ca4a3df93aa4e22f83d20226080ba748a58607")
AGENT_FILES = ("CLAUDE.md", "AGENTS.md", ".claude", ".mcp.json", ".agents", ".cursor")


class Stop(Exception):
    """A reason to end the whole run, written for the person who started it."""


def git(*args, cwd, lazy=False, text=None, check=True):
    """Runs git without any configuration of this machine. lazy allows it to download missing file contents."""
    env = {k: v for k, v in os.environ.items() if not k.startswith("GIT_")}
    env.update(GIT_TERMINAL_PROMPT="0", GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1",
               GIT_LFS_SKIP_SMUDGE="1", GIT_NO_LAZY_FETCH="0" if lazy else "1", GIT_OPTIONAL_LOCKS="0", LC_ALL="C")
    fixed = ["-c", "core.hooksPath=/dev/null", "-c", "init.defaultBranch=main", "-c", "advice.detachedHead=false",
             "-c", "protocol.allow=never", "-c", "protocol.https.allow=always",
             "-c", "http.lowSpeedLimit=1000", "-c", "http.lowSpeedTime=60"]
    if ALLOW_FILE: fixed += ["-c", "protocol.file.allow=always"]
    done = subprocess.run(["git", *fixed, *args], cwd=cwd, env=env, input=text, capture_output=True,
                          encoding="utf-8", errors="surrogateescape")
    if done.returncode and check: raise Stop(f"git {args[0]} failed in {cwd}: {done.stderr.strip()[-500:]}")
    return done.stdout if done.returncode == 0 else None


ALLOW_FILE = False  # only the tests set this, to read repositories on this disk


def held_out(path):
    """Returns a function that says whether a repository belongs to B1. Its records are neither kept nor printed."""
    if path: data = Path(path).read_bytes()
    else:
        done = subprocess.run(["curl", "--silent", "--show-error", "--fail", "--proto", "=https", "--max-time", "120",
                               "--max-filesize", "50000000", "--user-agent", "curl", "--", B1[0]], capture_output=True)
        if done.returncode: raise Stop(f"the B1 list could not be read, curl exit {done.returncode}")
        data = done.stdout
        if hashlib.sha256(data).hexdigest() != B1[1]: raise Stop("the B1 list is not the pinned file, its SHA-256 differs")
    text = data.decode("utf-8", "replace").lower()

    def listed(repo):
        owner, name = repo.lower().split("/")
        return any(re.search(p, text) for p in (rf"(?<![\w.-]){re.escape(owner)}/{re.escape(name)}(?![\w-])",
                                                rf"::(?:{re.escape(owner)}-)?{re.escape(name)}-"))
    return listed


def parents(repo, commit):
    head = git("cat-file", "-p", commit, cwd=repo).split("\n\n", 1)[0]
    return re.findall(r"^parent ([0-9a-f]{40,64})$", head, re.M)


def about(repo, commit, form):
    """One line about a commit. This reads only the commit. "git show" would compare a merge with its parents, and for
    that it needs file contents, which are not here yet."""
    return git("rev-list", "--no-walk", "--no-commit-header", f"--format={form}", commit, cwd=repo).strip()


def have(repo, commit):
    return git("cat-file", "-e", commit + "^{commit}", cwd=repo, check=False) is not None


def changed(repo, base, head):
    """(path, blob before or None, blob after or None) of each changed file. Submodules have no blobs."""
    fields = git("diff-tree", "-r", "--no-renames", "--no-abbrev", "-z", base, head, cwd=repo).split("\0")
    rows = []
    for meta, path in zip(fields[0::2], fields[1::2]):
        old_mode, new_mode, old, new, _ = meta.lstrip(":").split(" ")
        keep = lambda mode, blob: blob if mode not in ("000000", "160000") else None
        rows.append((path, keep(old_mode, old), keep(new_mode, new)))
    return rows


def judge(repo, row, commit, above):
    """(reason or None, facts). None means that this is the pull request of the row."""
    subject = about(repo, commit, "%s")
    pull = PULL.search(subject)
    if not pull: return "no pull request number", {}
    facts = {"number": int(pull[1] or pull[3]), "subject": subject}
    if pull[1] and len(above) != 2: return "a merge without two parents", facts
    writer = about(repo, above[1] if len(above) == 2 else commit, "%an <%ae>")
    if BOT.search(writer) or BOT.search(pull[2] or ""): return "written by a bot", facts
    files = changed(repo, above[0], commit)
    if not FILES[0] <= len(files) <= FILES[1]: return f"{len(files)} changed files", facts
    speaks = lambda path, names: any(re.search(SOURCE[n], path, re.I) for n in names)
    source = [p for p, _, _ in files if speaks(p, row["languages"]) and not TEST.search(p)]
    if len(source) < SOURCES: return f"{len(source)} changed source files that are no tests", facts
    lines = git("diff", "--numstat", "--no-renames", above[0], commit, cwd=repo, lazy=True).splitlines()  # downloads the contents in one go
    blobs = [b for _, old, new in files for b in (old, new) if b]
    sizes = git("cat-file", "--batch-check=%(objectsize)", cwd=repo, lazy=True, text="\n".join(blobs) + "\n").split()
    if not all(s.isdigit() for s in sizes) or len(sizes) != len(blobs): raise Stop(f"sizes of {commit} could not be read")
    total = sum(map(int, sizes))
    if total > BYTES: return f"{total} bytes of changed files", facts
    count = lambda k: sum(int(l.split("\t")[k]) for l in lines if l.split("\t")[k].isdigit())
    facts.update(base=above[0], head=commit, merged_as="merge commit" if len(above) == 2 else "one commit",
                 changed_files=len(files), source_files=len(source), tests=sum(bool(TEST.search(p)) for p, _, _ in files),
                 changed_bytes=total, added_lines=count(0), deleted_lines=count(1),
                 languages=[n for n in SOURCE if any(speaks(p, [n]) for p, _, _ in files)], paths=[p for p, _, _ in files])
    return None, facts


def walk(row, url, repo):
    """Follows the rule. Returns the facts of the pull request that was taken, and all rows of the walk."""
    repo.mkdir(parents=True); git("init", "-q", "--template=", cwd=repo); git("remote", "add", "origin", url, cwd=repo)
    for depth in DEPTHS:
        git("fetch", "-q", "--filter=blob:none", "--no-tags", "--no-recurse-submodules", f"--depth={depth}", "origin", row["pin"], cwd=repo, lazy=True)
        rows, commit = [], (parents(repo, row["pin"]) or [None])[0]
        while commit and have(repo, commit):
            above = parents(repo, commit)
            if not all(have(repo, p) for p in above): break  # the edge of what was fetched, get more history
            if not above: return None, rows
            why, facts = judge(repo, row, commit, above)
            rows.append((row["id"], commit, facts.get("number", ""), why or "TAKEN"))
            if why is None: return facts, rows
            commit = above[0]
    return None, rows


def leaves(repo, commit):
    """Symbolic links that point outside of the repository."""
    out = []
    for line in filter(None, git("ls-tree", "-r", "-z", commit, cwd=repo).split("\0")):
        meta, path = line.split("\t", 1)
        if not meta.startswith("120000"): continue
        target = git("cat-file", "blob", meta.split()[2], cwd=repo)
        if target.startswith("/") or os.path.normpath(os.path.join(os.path.dirname(path), target)).startswith(".."): out.append(path)
    return out


def take(facts, url, repo):
    """Makes the repository both tools get: real commits, main and pr, no remote, a clean working tree."""
    repo.mkdir(parents=True); git("init", "-q", "--template=", cwd=repo)
    git("fetch", "-q", "--no-tags", "--no-recurse-submodules", "--depth=2", url, facts["head"], cwd=repo, lazy=True)
    git("update-ref", "refs/heads/main", facts["base"], cwd=repo); git("update-ref", "refs/heads/pr", facts["head"], cwd=repo)
    outside = leaves(repo, facts["head"])
    if outside: git("config", "core.symlinks", "false", cwd=repo)  # such links become small text files, for both tools alike
    git("checkout", "-q", "-f", "pr", cwd=repo)
    if git("merge-base", "main", "pr", cwd=repo).strip() != facts["base"]: raise Stop(f"{repo}: main is not the base of pr")
    if git("status", "--porcelain", cwd=repo) or git("remote", cwd=repo): raise Stop(f"{repo}: not clean")
    if len(changed(repo, "main", "pr")) != facts["changed_files"]: raise Stop(f"{repo}: other changed files than in the walk")
    top = git("ls-tree", "--name-only", "-z", "pr", cwd=repo).split("\0")
    return {"links_outside": outside, "agent_files": [n for n in AGENT_FILES if n in top],
            "files_in_repository": git("ls-tree", "-r", "--name-only", "-z", "pr", cwd=repo).count("\0")}


def main(argv=None):
    p = argparse.ArgumentParser(description="Choose and fetch the pull requests of the head-to-head.")
    p.add_argument("folder", help="a folder that does not exist yet")
    p.add_argument("--repositories", default=HERE / "repositories.json")
    p.add_argument("--b1-file", help="a copy of the B1 list, for tests")
    p.add_argument("--from", dest="source", default="https://github.com/{repo}.git", help="for tests")
    a = p.parse_args(argv)
    out, listing = Path(a.folder).resolve(), Path(a.repositories).read_bytes(); spec = json.loads(listing)
    if a.source.startswith("file:"): globals()["ALLOW_FILE"] = True
    if out.exists(): raise Stop(f"{out} exists already, name a new folder")
    if not out.parent.is_dir(): raise Stop(f"{out.parent} is no folder")
    if shutil.disk_usage(out.parent).free < FREE_BYTES: raise Stop("less than 5 GB of free disk space")
    out.mkdir(); listed = held_out(a.b1_file)
    rows, reserve, notes = [], spec["reserve"], []
    for row in spec["rows"]:
        if not listed(row["repo"]): rows.append(row); continue
        if reserve and not listed(reserve["repo"]):
            notes.append(f"{row['repo']} is in B1, replaced by {reserve['repo']}"); rows.append(reserve); reserve = None
        else: notes.append(f"{row['repo']} is in B1, no reserve left, the row is missing")
    prs, log = [], ["row\tcommit\tpull request\treason"]
    for row in rows:
        url = a.source.format(repo=row["repo"]); print(f"{row['repo']} ...", flush=True)
        facts, seen = walk(row, url, out / "walk" / row["id"]); log += ["\t".join(map(str, r)) for r in seen]
        (out / "WALK.tsv").write_text("\n".join(log) + "\n")
        if facts is None: notes.append(f"{row['repo']}: no pull request in {len(seen)} commits, the row is missing"); continue
        extra = take(facts, url, out / "prs" / row["id"])
        prs.append({"id": row["id"], "repo": row["repo"], "url": f"https://github.com/{row['repo']}/pull/{facts['number']}",
                    "row_languages": row["languages"], "commits_walked": len(seen), **facts, **extra})
        print(f"  #{facts['number']} {facts['base'][:12]}..{facts['head'][:12]}, {facts['changed_files']} files, {', '.join(facts['languages'])}")
    doc = {"schema": "h2h.prs/0", "rule_sha256": hashlib.sha256(Path(__file__).read_bytes()).hexdigest(),
           "repositories_sha256": hashlib.sha256(listing).hexdigest(), "b1_list": "a file given by hand, not compared with the pin" if a.b1_file else f"pinned, SHA-256 {B1[1]}", "notes": notes,
           "fetched": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"), "prs": prs}
    (out / "PRS.json").write_text(json.dumps(doc, indent=1, ensure_ascii=False) + "\n")
    for n in notes: print("note:", n)
    print(f"{len(prs)} pull requests of {len(spec['rows'])} rows\n{out / 'PRS.json'}")
    return 0 if len(prs) == len(spec["rows"]) else 3


if __name__ == "__main__":
    try: sys.exit(main())
    except Stop as why: sys.exit(f"stopped: {why}")
