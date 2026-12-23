#!/usr/bin/env python3
"""Run the head-to-head: one run at a time, in an order that is fixed before the first one.

    python3 -I run.py pilot <folder of make_pilot.py> <config.json> <new folder>    prepares one run of each arm, never scored
    python3 -I run.py plan  <folder of fetch_prs.py>  <config.json> <new folder>    prepares the scored runs
    python3 -I run.py go    <that folder> [--arms A0,V0] [--most 10]                does the runs that are missing
    python3 -I run.py state <that folder>                                           shows what is done
    python3 -I run.py hashes                                                        prints the rows of our files for the amendment

Arms: A0 Archify Code Analysis and V0 veryn, both without a model, 5 runs each. A1 the skill archify-pr and V1 the skill of
veryn, both through Claude Code with the same prompt but for one sentence, 3 runs each. The arm that goes first changes with
every pull request and every run. pilot and plan refuse to start before an amendment of PREREGISTRATION.md names both tools and
the SHA-256 of each of our files, and before truth.py has written what is true. They copy both tools into the new folder and
write PLAN.json with the SHA-256 of every script, tool and input, and of the truth. go refuses to work when one has changed.
What ends a run: ok, failed, timeout and budget are results of the tool and are never repeated. refused means that the
provider did not serve us (not signed in, usage limit, overload): go stops, and the same run is made later. void means that
our own set-up was wrong: it is repeated, twice at most. Every attempt is kept, whatever it was. No run starts while less than
12 GB of the disk are free.
A0 and V0 have no network and can write only into their own folder, enforced by the system (macOS). A1 and V1 need the
network for the model. They run with the login of the person who starts them, with a short list of allowed commands."""
import argparse, datetime, fcntl, functools, hashlib, json, os, re, shutil, signal, subprocess, sys, threading, time
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from fetch_prs import Stop, git  # noqa: E402

ARMS = {"A0": "Archify Code Analysis, no model", "V0": "veryn, no model", "A1": "Archify, skill archify-pr through Claude Code", "V1": "veryn, its skill through Claude Code"}
PAIRS = (("A0", "V0", 5), ("A1", "V1", 3))
LIMIT = 1200  # seconds for each run, the limit that Archify's own benchmark protocol proposes
GRACE = 10  # seconds between the request to stop and the end by force
ATTEMPTS = 3
FREE_BYTES = 12 * 2**30  # no run starts with less, that is a condition of the approval
SCRIPTS = ("RUBRIC.md", "PROMPT.txt", "repositories.json", "fetch_prs.py", "make_pilot.py", "run.py", "readers.py", "truth.py", "score.py", "sheet.py",
           "judges/judge_ts.cjs", "judges/judge_bun.js", "judges/judge_java.py", "judges/link.py")
# The compiler of each row, as the amendment says. The pass with the two exchanged is published beside the result and never counts.
COMPILERS = {"p1-documenso": "TypeScript 5.8.3", **dict.fromkeys(("p2-umami", "p3-fastapi-template", "p4-gogs", "p5-bevy", "p6-petclinic"), "TypeScript 6.0.3")}
REGISTRATION = "benchmarks/PREREGISTRATION.md"
SKILL = {"A1": ("archify-pr", "Use the archify-pr skill and build its complete pack for this change."),
         "V1": ("veryn", "Use the veryn skill and save its map of this change.")}
ASKED = """Do not use any tool. Which instructions were you given in this session, beside this message? Name the path of every instruction file, every memory and every skill that you know of, each with the first line of its text. Where there is none, say none."""
OFFLINE = '(version 1)(allow default)(deny network*)(deny file-write*)(allow file-write* (subpath (param "RUN")) (subpath "/dev"))'
REFUSED = re.compile(r"usage limit|limit reached|hit your .{0,40}limit|rate.?limit|overloaded|not logged in|/login|invalid api key|credit balance|out of .{0,20}usage|API Error:? \(?(?:401|403|429|5\d\d)", re.I)
# Files above the folder of a session that Claude Code would read as instructions or settings of the project.
FOREIGN = ("CLAUDE.md", "CLAUDE.local.md", "AGENTS.md", ".claude", ".mcp.json", ".git")
now = lambda: datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ")


def digest(path):
    """SHA-256 of a file, or one over the names, modes and contents of a folder."""
    path = Path(path); total = hashlib.sha256()
    if path.is_file():
        with open(path, "rb") as f: return hashlib.file_digest(f, "sha256").hexdigest()
    for p in sorted(path.rglob("*")):
        if "__pycache__" in p.parts: continue  # Python writes it by itself
        if p.is_symlink(): total.update(f"{p.relative_to(path)}\0link\0{os.readlink(p)}\n".encode())
        elif p.is_file(): total.update(f"{p.relative_to(path)}\0{p.stat().st_mode & 0o111:o}\0{digest(p)}\n".encode())
    return total.hexdigest()


def copy(source, target):
    """A copy that shares its blocks with the original where the file system can do that."""
    subprocess.run(["cp", *(["-Rc"] if sys.platform == "darwin" else ["-a", "--reflink=auto"]), str(source), str(target)], check=True)


def save(path, doc): path.write_text(json.dumps(doc, indent=1, ensure_ascii=False) + "\n")


@functools.lru_cache
def real_git():
    """On macOS /usr/bin/git only looks for the real one and keeps the answer in a file that our runs cannot write, so each
    call would search again. Both tools get the real one."""
    found = shutil.which("git")
    if not found: raise Stop("git was not found")
    if sys.platform == "darwin":
        asked = subprocess.run(["/usr/bin/xcrun", "--find", "git"], capture_output=True, text=True)
        if asked.returncode == 0: found = asked.stdout.strip()
    return os.path.realpath(found)


def room(folder):
    if shutil.disk_usage(folder).free < FREE_BYTES: raise Stop(f"less than {FREE_BYTES // 2**30} GB of the disk are free, no run starts now")


def said(*command): return subprocess.run([str(c) for c in command], capture_output=True, text=True, timeout=60).stdout.strip()


# ---- preparing ----

def changes(kind, data):
    """The pull requests, or the made-up changes of the pilot."""
    if kind == "pilot":
        truth = json.loads((data / "TRUTH.json").read_text())["repositories"]
        ends = {"ts": (".ts", ".tsx"), "py": (".py",), "java": (".java",)}
        return [{"id": n, "folder": n, "base": t["base"], "head": t["head"], "paths": t["changed"], "languages": [l for l, e in ends.items() if any(p.endswith(e) for p in t["changed"])]} for n, t in truth.items()]
    return [{"id": p["id"], "folder": f"prs/{p['id']}", **{k: p[k] for k in ("base", "head", "paths", "languages", "url")}} for p in json.loads((data / "PRS.json").read_text())["prs"]]


def registered(config, listing):
    """The amendment has to name exactly what is used here. It is read from its commit, not from a file that somebody can edit.
    A value counts only as a whole word, because 2.1.35 also stands in 2.1.356. Returns the text."""
    text = git("show", f"{config['amendment_commit']}:{REGISTRATION}", cwd=config["repository"]); a, c = config["archify"], config["claude"]
    used = [*((n, digest(HERE / n)) for n in SCRIPTS), (listing.name, digest(listing)), ("Archify", a["commit"]), ("Node", said(config["node"], "--version")),
            ("Claude Code", c["version"]), ("the program of Claude Code", digest(Path(c["program"]).resolve())), ("the model", c["model"])]
    strange = [f"{what} {value or 'without a version'}" for what, value in used if not value or not re.search(rf"(?<![\w.-]){re.escape(value)}(?![\w-]|\.\d)", text)]
    if strange: raise Stop(f"the amendment does not name this: {', '.join(strange)}")
    return text


def settled(folder, rows, text):
    """What is true has to be written down before the first run, for these commits, with the compiler that the amendment names for
    each row, and nobody may have changed it."""
    import truth  # here, because truth.py needs this file
    for row in rows:
        if not all((Path(folder) / n).is_file() for n in (f"{row['id']}.json", "SHA256.txt")): raise Stop(f"{row['id']}: there is no truth yet, see truth.py. It has to be there before the first run")
        known = truth.load(folder, row["id"])
        if (known["base"], known["head"]) != (row["base"], row["head"]): raise Stop(f"{row['id']}: the truth is about other commits")
        if other := [j for j in known["judges"] if any(h not in text for h in re.findall(r"[0-9a-f]{64}", j))]: raise Stop(f"{row['id']}: the amendment does not name this judge: {other[0]}")
        if (first := COMPILERS.get(row["id"])) and not any(j.startswith(f"{first}, ") for j in known["judges"]): raise Stop(f"{row['id']}: the truth has to come from {first}, but its judges are {'; '.join(known['judges'])}")


def prepare(kind, data, config_file, out):
    data, out, config = Path(data).resolve(), Path(out).resolve(), json.loads(Path(config_file).read_text())
    if out.exists(): raise Stop(f"{out} exists already, name a new folder")
    if config.get("schema") != "h2h.config/0": raise Stop("the config has another schema")
    if gone := [n for n in SCRIPTS if not (HERE / n).exists()]: raise Stop(f"{', '.join(gone)} is missing, so the rules of the comparison would not be frozen")
    if not str(config.get("approved_by", "")).strip(): raise Stop("approved_by is empty. The maintainer has to approve every run of another product, see PREREGISTRATION.md")
    if not re.fullmatch(r"[0-9a-f]{40}", config.get("amendment_commit", "")): raise Stop("amendment_commit is missing. The amendment that names both tools and their settings has to be merged before any run, also before the pilot")
    text = registered(config, data / ("TRUTH.json" if kind == "pilot" else "PRS.json"))
    near = [str(p / n) for p in out.parents for n in FOREIGN if (p / n).exists()]
    if near: raise Stop(f"a session in this folder would also read {near[0]}. Name a folder outside of every project and of the home folder, for example below /private/tmp")
    room(out.parent)
    archify, veryn, claude = config["archify"], config["veryn"], config["claude"]
    if digest(veryn["program"]) != veryn["sha256"]: raise Stop("the program of veryn is not the one in the config, its SHA-256 differs")
    version = json.loads((Path(archify["checkout"]) / "archify" / "package.json").read_text())["version"]
    if version != archify["version"]: raise Stop(f"the checkout of Archify has version {version}, the config says {archify['version']}")
    if git("rev-parse", "HEAD", cwd=archify["checkout"]).strip() != archify["commit"] or git("status", "--porcelain", "--ignored", cwd=archify["checkout"]): raise Stop(f"the checkout of Archify is not commit {archify['commit']}, or a file in it was changed")
    if said(claude["program"], "--version").split()[:1] != [claude["version"]]: raise Stop(f"Claude Code is not version {claude['version']}")
    rows = changes(kind, data); settled(config["truth"], rows, text); out.mkdir(); tools = out / "tools"; tools.mkdir()
    for name in ("archify", "archify-pr"): copy(Path(archify["checkout"]) / name, tools / name)
    copy(Path(veryn["program"]).resolve(), tools / "veryn-program"); copy(Path(veryn["skill"]).resolve(), tools / "veryn")
    for arm in ("A", "V"): (tools / f"bin-{arm}").mkdir(); os.symlink(os.path.realpath(config["node"]), tools / f"bin-{arm}" / "node")
    os.symlink(tools / "veryn-program", tools / "bin-V" / "veryn")
    for row in rows:
        repo = data / row["folder"]; tips = [git("rev-parse", b, cwd=repo).strip() for b in ("main", "pr", "HEAD")]
        if tips != [row["base"], row["head"], row["head"]]: raise Stop(f"{repo}: main or pr is not the commit in the list")
        if git("status", "--porcelain", cwd=repo) or git("remote", cwd=repo): raise Stop(f"{repo}: not clean, or it has a remote")
    cells = []
    for one, two, runs in PAIRS:
        for run in range(1, 2 if kind == "pilot" else runs + 1):
            for i, row in enumerate(rows): cells += [{"pr": row["id"], "arm": arm, "run": run} for arm in ((one, two) if (i + run) % 2 else (two, one))]
    settings = {"archify": {k: archify[k] for k in ("commit", "version", "not_run")}, "veryn": {k: veryn[k] for k in ("commit", "sha256")}, "claude": {k: claude[k] for k in ("version", "model", "effort", "budget_usd")}, "node": said(config["node"], "--version"), "git": said(real_git(), "--version"), "veryn_version": said(tools / "veryn-program", "--version")}
    save(out / "PLAN.json", {"schema": "h2h.plan/0", "scored": kind == "plan", "approved_by": config["approved_by"], "amendment_commit": config.get("amendment_commit") or None, "written": now(), "limit_seconds": LIMIT, "settings": settings,
                             "machine": {"os": said("uname", "-sr"), "arch": said("uname", "-m"), "cpus": os.cpu_count()}, "claude_program": str(Path(claude["program"]).resolve()), "git_program": real_git(), "data": str(data), "truth": str(Path(config["truth"]).resolve()), "prs": rows, "cells": cells, "frozen": {}})
    plan = json.loads((out / "PLAN.json").read_text()); plan["frozen"] = frozen(out, plan); save(out / "PLAN.json", plan)
    print(f"{out / 'PLAN.json'}\n{len(cells)} runs: " + ", ".join(f"{sum(c['arm'] == a for c in cells)} {a}" for a in ARMS) + ("" if plan["scored"] else ", NOT scored"))
    return plan


def frozen(out, plan):
    """SHA-256 of all that must not change between the first and the last run."""
    listing = Path(plan["data"]) / ("PRS.json" if plan["scored"] else "TRUTH.json")
    things = {**{n: HERE / n for n in SCRIPTS}, **{f"tools/{n}": out / "tools" / n for n in ("archify", "archify-pr", "veryn-program", "veryn")},
              "node": out / "tools" / "bin-A" / "node", "claude": Path(plan["claude_program"]), "git": Path(plan["git_program"]), listing.name: listing, "truth": Path(plan["truth"]) / "SHA256.txt"}
    return {name: digest(os.path.realpath(path)) for name, path in things.items()}


# ---- running ----

def spawn(command, cwd, env, stdout, stderr, limit):
    """Runs one command in a process group of its own and waits for it. Returns its exit, time, processor time and memory."""
    late = threading.Event()
    with open(stdout, "wb") as o, open(stderr, "wb") as e:
        start = time.monotonic(); child = subprocess.Popen([str(c) for c in command], cwd=cwd, env=env, stdin=subprocess.DEVNULL, stdout=o, stderr=e, start_new_session=True)
        def end(how):
            try: os.killpg(child.pid, how)
            except (ProcessLookupError, PermissionError): pass
        clocks = [threading.Timer(limit, lambda: (late.set(), end(signal.SIGTERM))), threading.Timer(limit + GRACE, lambda: end(signal.SIGKILL))]
        for c in clocks: c.daemon = True; c.start()
        try: _, status, used = os.wait4(child.pid, 0)
        finally:
            for c in clocks: c.cancel()
        seconds = time.monotonic() - start; child.returncode = os.waitstatus_to_exitcode(status)
        end(signal.SIGKILL)  # what the command left behind in its own group, for example a browser
    return {"exit": child.returncode, "seconds": round(seconds, 3), "cpu_seconds": round(used.ru_utime + used.ru_stime, 3), "max_rss_bytes": used.ru_maxrss * (1 if sys.platform == "darwin" else 1024), "timeout": late.is_set()}


def offline(command, folder):
    return ["/usr/bin/sandbox-exec", "-D", f"RUN={folder}", "-p", OFFLINE, *command] if sys.platform == "darwin" else command


def path_of(plan, tools, side):
    """The same for both tools but for its first folder, which holds node and, for veryn, the program."""
    return f"{tools / ('bin-' + side)}:{Path(plan['git_program']).parent}:/usr/bin:/bin"


def bare(plan, folder, tools, side):
    """The environment of the two arms without a model: no login, no home folder of a person, the same for both."""
    for name in ("home", "tmp"): (folder / name).mkdir()
    return {"HOME": str(folder / "home"), "PATH": path_of(plan, tools, side), "TMPDIR": str(folder / "tmp"), "LANG": "en_US.UTF-8", "GIT_CONFIG_GLOBAL": "/dev/null", "GIT_CONFIG_NOSYSTEM": "1", "GIT_TERMINAL_PROMPT": "0",
            "ARCHIFY_UPDATE_CHECK_DISABLED": "1", "ARCHIFY_GH": "/usr/bin/false", "GH_CONFIG_DIR": str(folder / "home" / "gh")}


def run_analysis(plan, pr, folder, tools):
    """A0. One command for each language of the change, because the tool reads one language in each run."""
    env, parts, more = bare(plan, folder, tools, "A"), [], {}
    def ask(name, *language):
        command = ["node", tools / "archify" / "bin" / "archify.mjs", "code-analysis", "prepare", folder / "desk" / "repo", "--base", pr["base"], "--head", pr["head"], *language, "--locale", "en", "--out", folder / "desk" / "out" / name]
        used = spawn(offline(command, folder), folder / "desk", env, folder / f"{name}.stdout", folder / f"{name}.stderr", LIMIT)
        part = {"language": name, "outcome": "timeout" if used["timeout"] else "ok" if used["exit"] == 0 else "failed", "reason": "", **used}
        if part["outcome"] == "failed":
            try: part["reason"] = "; ".join(f"{d['code']}: {d['message']}" for d in json.loads((folder / f"{name}.stdout").read_text())["diagnostics"])[:500]
            except (ValueError, KeyError, TypeError): part["reason"] = (folder / f"{name}.stderr").read_text(errors="replace").strip()[-500:]
        return part
    for language in pr["languages"]:
        why = plan["settings"]["archify"]["not_run"].get(language)
        parts.append({"language": language, "outcome": "not-run", "reason": why} if why else ask(language, "--language", language))
    # Only in the pilot, and in no count: what the tool says about a change in several languages when nobody names one.
    if not plan["scored"] and len(pr["languages"]) > 1: more["without_language"] = ask("no-language")
    ran = [p for p in parts if p["outcome"] != "not-run"]
    outcome = "not-run" if not ran else "ok" if any(p["outcome"] == "ok" for p in ran) else ran[0]["outcome"]
    return {"outcome": outcome, "reason": "; ".join(f"{p['language']}: {p['reason'] or p['outcome']}" for p in parts if p["outcome"] != "ok"), "parts": parts, **more,
            **{k: round(sum(p[k] for p in ran), 3) for k in ("seconds", "cpu_seconds")}, "max_rss_bytes": max((p["max_rss_bytes"] for p in ran), default=0), "exit": max((p["exit"] for p in ran), key=abs, default=None)}


def run_veryn(plan, pr, folder, tools):
    """V0. One command for the whole change. Exit 0, 3 and 4 are answers, see the help text of the command."""
    command = [tools / "veryn-program", "check", "main", "--json", "--view", folder / "desk" / "out" / "map.html"]
    used = spawn(offline(command, folder), folder / "desk" / "repo", bare(plan, folder, tools, "V"), folder / "desk" / "out" / "report.json", folder / "veryn.stderr", LIMIT)
    good = used["exit"] in (0, 3, 4)
    return {"outcome": "timeout" if used["timeout"] else "ok" if good else "failed", "reason": "" if good else (folder / "veryn.stderr").read_text(errors="replace").strip()[-500:], **used}


def permissions(arm, folder):
    """What the agent may do without asking. Nobody is there to answer, so everything else is denied. Reading and writing files
    is not in the list: Claude Code allows both inside of its start folder, and in the list they would hold for the whole disk."""
    spots = [f"{p}.claude/skills/" for p in ("", "./", "../", f"{folder}/desk/")]
    own = [f"Bash(node {s}{t}/bin/*)" for s in spots for t in ("archify", "archify-pr")] if arm == "A1" else ["Bash(veryn *)"]
    never = ["WebFetch", "WebSearch", *(f"Bash({c} *)" for c in ("gh", "glab", "curl", "wget", "npm", "npx", "git push", "git fetch", "git pull", "git remote")), "Bash(* pr attach *)"]
    return ["Skill", *own], never


def run_agent(plan, pr, folder, tools, arm):
    """A1 and V1. A new session of Claude Code in a folder that holds the repository, the skill and an empty folder out."""
    name, sentence = SKILL[arm]; desk, c = folder / "desk", plan["settings"]["claude"]; (desk / ".claude" / "skills").mkdir(parents=True)
    for skill in ("archify", "archify-pr") if arm == "A1" else ("veryn",): copy(tools / skill, desk / ".claude" / "skills" / skill)
    (folder / "gh").mkdir(); allow, never = permissions(arm, folder); prompt = (HERE / "PROMPT.txt").read_text().replace("{skill}", sentence); (folder / "prompt.txt").write_text(prompt)
    env = {k: os.environ[k] for k in ("HOME", "USER", "LOGNAME", "SHELL", "TMPDIR", "TERM") if k in os.environ}
    env.update(LANG="en_US.UTF-8", PATH=path_of(plan, tools, arm[0]) + ":/usr/sbin:/sbin", GIT_CONFIG_GLOBAL="/dev/null", GIT_CONFIG_NOSYSTEM="1", GIT_TERMINAL_PROMPT="0", ARCHIFY_UPDATE_CHECK_DISABLED="1", ARCHIFY_GH="/usr/bin/false",
               GH_CONFIG_DIR=str(folder / "gh"), DISABLE_AUTOUPDATER="1", CLAUDE_CODE_DISABLE_AUTO_MEMORY="1")
    command = lambda words: [plan["claude_program"], "-p", words, "--output-format", "stream-json", "--verbose", "--setting-sources", "project", "--strict-mcp-config", "--no-session-persistence", "--permission-mode", "acceptEdits", "--permission-prompts", "none",
               "--model", c["model"], "--effort", c["effort"], "--max-budget-usd", c["budget_usd"], "--disallowedTools", *never, "--allowedTools", *allow]
    def session(words, file):
        used = spawn(command(words), desk, env, folder / f"{file}.jsonl", folder / f"{file}.stderr", LIMIT)
        outcome, reason, facts = judge(events(folder / f"{file}.jsonl"), (folder / f"{file}.stderr").read_text(errors="replace"), c, name, used["timeout"])
        return {"outcome": outcome, "reason": reason, "session": facts, **used}
    did = session(prompt, "session")
    # Only in the pilot, once for each arm, and in no count: does a session know something that is not from its own project?
    if not plan["scored"] and did["outcome"] == "ok" and pr["id"] == plan["prs"][0]["id"]: did["told"] = session(ASKED, "told")
    return did


def events(path):
    out = []
    for line in path.read_text("utf-8", errors="replace").splitlines():
        try: row = json.loads(line)
        except ValueError: continue
        if isinstance(row, dict): out.append(row)
    return out


FIELDS = {"input": ("inputTokens", "input_tokens"), "output": ("outputTokens", "output_tokens"), "cache_read": ("cacheReadInputTokens", "cache_read_input_tokens"), "cache_write": ("cacheCreationInputTokens", "cache_creation_input_tokens")}


def tokens(rows, result):
    """All models that worked in the session. Without a final event the messages are added up, each of them once."""
    if result and result.get("modelUsage"): uses, at, whole = result["modelUsage"], 0, True
    else:
        last = {m["id"]: m for m in (r["message"] for r in rows if r.get("type") == "assistant") if m.get("usage")}; uses, at, whole = {}, 1, False
        for m in last.values():
            for f in FIELDS.values(): uses.setdefault(m.get("model"), {}); uses[m.get("model")][f[1]] = uses[m.get("model")].get(f[1], 0) + (m["usage"].get(f[1]) or 0)
    models = {name: {k: u.get(f[at]) or 0 for k, f in FIELDS.items()} for name, u in uses.items()}
    return {**{k: sum(m[k] for m in models.values()) for k in FIELDS}, "models": models, "complete": whole}


def judge(rows, errors, wanted, skill, late):
    """What a session is worth: its outcome, the reason in words, and its numbers."""
    first = next((r for r in rows if r.get("type") == "system" and r.get("subtype") == "init"), None); result = next((r for r in reversed(rows) if r.get("type") == "result"), None)
    words = str((result or {}).get("result") or "") + (" " + errors if not result or result.get("is_error") else "")
    facts = {"tokens": tokens(rows, result), "turns": (result or {}).get("num_turns"), "cost_usd": (result or {}).get("total_cost_usd"), "answer": (result or {}).get("result"), "ended": (result or {}).get("subtype"),
             "denied": [(d.get("tool_input") or {}).get("command") or d.get("tool_name") for d in (result or {}).get("permission_denials") or []], "model": (first or {}).get("model"), "skills": (first or {}).get("skills"), "memory_paths": (first or {}).get("memory_paths")}
    if (not result or result.get("is_error")) and not late and REFUSED.search(words): return "refused", words.strip()[:300], facts
    if not first: return "void", "the session did not start: " + (errors.strip()[-300:] or "no output"), facts
    names = [s if isinstance(s, str) else s.get("name") for s in first.get("skills") or []]
    for fault, why in ((skill not in names, f"the skill {skill} was not loaded, loaded: {names}"), (first.get("plugins"), f"plugins were loaded: {first.get('plugins')}"), (first.get("mcp_servers"), f"MCP servers were loaded: {first.get('mcp_servers')}"), (first.get("model") != wanted["model"], f"another model: {first.get('model')}")):
        if fault: return "void", why, facts
    if late: return "timeout", f"stopped after {LIMIT} seconds", facts
    if not result: return "void", "the session ended without a final event", facts
    own = [c for c in facts["denied"] if re.search(r"archify(?:-pr)?/bin/|(?:^|[\s;&|(/])veryn\s", c or "") and " pr attach" not in c]
    if own: return "void", f"a command of the tool itself was denied: {own[0][:200]}", facts
    if result.get("subtype") == "error_max_budget_usd": return "budget", f"stopped at {wanted['budget_usd']} USD", facts
    if result.get("is_error") or result.get("subtype") != "success": return "void", f"Claude Code ended with {result.get('subtype')}: {words[:200]}", facts
    return "ok", "", facts


def records(out, cell):
    """All attempts of one run in the order in which they were made: attempt 10 comes after attempt 9."""
    found = (out / "runs" / cell["pr"] / cell["arm"]).glob(f"{cell['run']}-*/record.json")
    return [json.loads(p.read_text()) for p in sorted(found, key=lambda p: int(p.parent.name.split("-")[1]))]


def finished(rows): return bool(rows) and (rows[-1]["outcome"] not in ("refused", "void") or sum(r["outcome"] == "void" for r in rows) >= ATTEMPTS)


def one_run(out, plan, cell, attempt):
    pr = next(p for p in plan["prs"] if p["id"] == cell["pr"]); tools = out / "tools"; folder = out / "runs" / cell["pr"] / cell["arm"] / f"{cell['run']}-{attempt}"
    if folder.exists(): raise Stop(f"{folder} has no record, so this run was interrupted. Please look at it, then give it another name")
    (folder / "desk" / "out").mkdir(parents=True); repo = folder / "desk" / "repo"; copy(Path(plan["data"]) / pr["folder"], repo)
    git("update-index", "-q", "--refresh", cwd=repo)  # a copied file has a new date, a user's index would be fresh
    start = {"schema": "h2h.run/0", **cell, "attempt": attempt, "scored": plan["scored"], "started": now(), "load_before": [round(x, 2) for x in os.getloadavg()]}
    did = run_analysis(plan, pr, folder, tools) if cell["arm"] == "A0" else run_veryn(plan, pr, folder, tools) if cell["arm"] == "V0" else run_agent(plan, pr, folder, tools, cell["arm"])
    record = {**start, **did, "repo_changed": bool(git("status", "--porcelain", cwd=repo)) or git("rev-parse", "HEAD", "main", "pr", cwd=repo).split() != [pr["head"], pr["base"], pr["head"]]}
    save(folder / "record.json", record); return record


def go(out, arms=tuple(ARMS), most=None):
    out = Path(out).resolve(); plan = json.loads((out / "PLAN.json").read_text()); lock = open(out / "LOCK", "a")
    try: fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
    except OSError: raise Stop("somebody else is running these runs already") from None
    is_now = frozen(out, plan); other = sorted(n for n in plan["frozen"].keys() | is_now.keys() if plan["frozen"].get(n) != is_now.get(n))
    if other: raise Stop(f"changed since the plan was written: {', '.join(other)}. Make a new plan, a part of the old runs cannot be mixed with new ones")
    did = 0
    for cell in [c for c in plan["cells"] if c["arm"] in arms]:
        while not finished(rows := records(out, cell)):
            if most is not None and did >= most: print("as many runs as you asked for"); return 0
            room(out); r = one_run(out, plan, cell, len(rows) + 1); did += 1
            print(f"{now()} {cell['pr']} {cell['arm']} run {cell['run']}: {r['outcome']}, {r['seconds']} s" + (f", {r['session']['tokens']['output']} tokens written" if "session" in r else "") + (f" ({r['reason'][:160]})" if r["reason"] else ""), flush=True)
            if r["outcome"] == "refused": print("The provider did not serve this run. It does not count. Start the same command again later."); return 5
    print("nothing is missing for " + ", ".join(arms)); return 0


def state(out):
    out = Path(out).resolve(); plan = json.loads((out / "PLAN.json").read_text()); left = 0
    for arm in ARMS:
        cells = [c for c in plan["cells"] if c["arm"] == arm]; rows = [records(out, c) for c in cells]; ends = [r[-1]["outcome"] for r in rows if finished(r)]; left += len(cells) - len(ends)
        print(f"{arm} {ARMS[arm]}: {len(ends)} of {len(cells)} done" + "".join(f", {ends.count(e)} {e}" for e in dict.fromkeys(ends)) + f", {sum(len(r) for r in rows)} attempts")
    return left


def main(argv=None):
    p = argparse.ArgumentParser(description="Run the head-to-head, one run at a time."); s = p.add_subparsers(dest="what", required=True)
    for name in ("pilot", "plan"): q = s.add_parser(name); q.add_argument("data"); q.add_argument("config"); q.add_argument("folder")
    q = s.add_parser("go"); q.add_argument("folder"); q.add_argument("--arms", default=",".join(ARMS)); q.add_argument("--most", type=int)
    s.add_parser("state").add_argument("folder"); s.add_parser("hashes"); a = p.parse_args(argv)
    if a.what == "hashes": print("\n".join(f"| `{n}` | `{digest(HERE / n)}` |" for n in SCRIPTS)); return 0
    if a.what in ("pilot", "plan"): prepare(a.what, a.data, a.config, a.folder); return 0
    if a.what == "state": state(a.folder); return 0
    arms = a.arms.split(",")
    if set(arms) - set(ARMS): raise Stop(f"unknown arm, there are {', '.join(ARMS)}")
    return go(a.folder, arms, a.most)


if __name__ == "__main__":
    try: sys.exit(main())
    except Stop as why: sys.exit(f"stopped: {why}")
