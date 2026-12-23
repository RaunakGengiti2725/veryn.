#!/usr/bin/env python3
"""Count what each tool found, by the rules of RUBRIC.md.

    python3 -I score.py <folder of run.py> <folder of truth.py> <new folder> [--partial] [--first-pair]

Writes RESULTS.json (everything), RESULTS.md (the tables) and NOT-JUDGED.tsv (each pair that counts for nobody, with the answers
of the judges and of both tools). The arrows that an agent drew are rated with sheet.py. Without --partial it refuses while a
run is missing. With --first-pair it scores A0 and V0 alone, as soon as all of their runs have ended, because nothing is
compared across the pairs. The same code scores both tools: a reader turns each output into the same form, and nothing below knows whose it is."""
import argparse, html, json, statistics, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from fetch_prs import Stop  # noqa: E402
import readers, run, truth  # noqa: E402

SIDES = ("base", "head")
WORDS = ("right", "right, no line", "wrong line", "wrong", "missing, listed", "missing, silent", "not judged", "beside")
EXISTS = ("right", "right, no line", "wrong line", "missing, listed", "missing, silent")
NOTHING = {"imports": [], "further": [], "unknown": [], "unread": [], "left_out": [], "changed": [], "facts": {}}
TEXTS = (".html", ".json", ".md", ".txt", ".svg")
MOST_BYTES = 50_000_000
OURS = ("missing", "unreadable", "void")  # no result of the tool: such a run gets no numbers, and the page is not complete


# ---- one output against the truth ----

def verdicts(known, shown):
    """One row for each pair of files: [side, importing file, changed file, word, is it shown, line that the tool shows]."""
    out, gone = [], readers.leaves_out(shown["left_out"])
    for side in SIDES:
        t = known["sides"][side]; sure = {(a, b): spans for a, b, spans in t["imports"]}; unsure = {(a, b) for a, b, _ in t["disputed"]}; near = {(a, b) for a, b, *_ in t["beside"]}
        files, judged = set(t["files"]), set(t["read"]) - set(t["errors"]); seen = {(r["from"], r["to"]): r for r in shown["imports"] if r["side"] == side}
        lines, unread = {}, {u["path"] for u in shown["unread"] if u["side"] == side}
        for u in shown["unknown"]:
            if u["side"] == side: lines.setdefault(u["path"], set()).add(u["line"])
        for pair in sorted(sure.keys() | unsure | seen.keys()):
            row, spans = seen.get(pair), sure.get(pair, []); inside = lambda line: any(a <= line <= b for a, b in spans); line = row["line"] if row else None
            if pair[0] in files and pair[0] not in judged and pair not in near: word = "not judged"
            elif spans and row: word = "right, no line" if line is None else "right" if inside(line) else "wrong line"
            elif spans: word = "missing, listed" if pair[0] in unread or gone(pair[0]) or any(map(inside, lines.get(pair[0], ()))) else "missing, silent"
            elif pair in unsure: word = "not judged"
            else: word = "beside" if pair in near else "wrong"
            out.append([side, *pair, word, bool(row), line])
    return out


def tally(rows):
    count = {w: sum(r[3] == w for r in rows) for w in WORDS}; return {"exist": sum(count[w] for w in EXISTS), **count}


def named(paths, pr, known):
    """How many of the changed files, and of the files that import one of them after the change, are among these paths."""
    one = known["one_step"]; judged = any(p in side["read"] for side in known["sides"].values() for p in pr["paths"])
    return {"changed": [len(set(pr["paths"]) & paths), len(pr["paths"])], "importers": [len(set(one) & paths), len(one)] if judged else None}


# ---- one run ----

def parsed(arm, record, folder, pr):
    """The output of an arm without a model, in the neutral form."""
    if arm == "V0": return readers.veryn(folder / "desk/out/report.json", pr["paths"])
    return readers.archify_analysis([folder / "desk/out" / p["language"] for p in record["parts"] if p["outcome"] == "ok"], pr["paths"])


def saved(folder, answer):
    """All text that an agent saved, and its answer. The same for both skills."""
    out = [answer or ""]
    for p in sorted((folder / "desk/out").rglob("*")):
        if p.is_file() and not p.is_symlink() and p.suffix.lower() in TEXTS and p.stat().st_size <= MOST_BYTES: out.append(html.unescape(p.read_text("utf-8", errors="replace")))
    return out


def arrow(edge):
    """What makes two arrows the same one: the files that both boxes cite. Words are not compared, an agent words them anew."""
    return json.dumps([edge["from_files"], edge["to_files"]]) if edge["from_files"] and edge["to_files"] else None


def cut_short(facts, seconds):
    """Why veryn stopped its own work, or None. If only its graph met a time limit, the report names no stage, see readers.GRAPH_SECONDS.
    A slow run that did finish can be caught too, so the reason gives both numbers."""
    if facts.get("cut"): return facts["cut"]
    if facts.get("limits") and seconds >= readers.GRAPH_SECONDS: return f"time limit during the graph, files with the reason limit: {facts['limits']}, seconds of the run: {seconds:g}"
    return None


def one_run(out, plan, cell, known):
    """The last attempt of one run, and what was found in it."""
    rows = run.records(out, cell); arm = cell["arm"]; pr = next(p for p in plan["prs"] if p["id"] == cell["pr"]); base = {**cell, "attempts": [r["outcome"] for r in rows]}
    if not run.finished(rows): return {**base, "outcome": "missing", "reason": ""}
    r = rows[-1]; folder = out / "runs" / cell["pr"] / arm / f"{cell['run']}-{r['attempt']}"; got = {**base, **{k: r.get(k) for k in ("outcome", "reason", "seconds", "cpu_seconds", "max_rss_bytes", "repo_changed", "load_before")}}
    if arm in ("A1", "V1"):
        got["tokens"] = {k: r["session"]["tokens"][k] for k in run.FIELDS}; got["cost_usd"], got["turns"], got["model"] = (r["session"][k] for k in ("cost_usd", "turns", "model"))
    try:
        if r["outcome"] == "ok" and arm in ("A0", "V0"): shown = parsed(arm, r, folder, pr)
        elif r["outcome"] == "ok" and arm == "A1":
            pack = readers.archify_pack(folder / "desk/out", (), r["session"]["answer"] or ""); got["arrows"] = pack["edges"]; got["facts"] = pack["facts"]
        elif r["outcome"] == "ok":
            pages = [p for p in sorted((folder / "desk/out").rglob("*.html")) if p.is_file()]
            if not pages: raise readers.NoOutput("no map was saved")
            got["maps"] = [run.digest(p) for p in pages]
    except readers.NoOutput as why: got["outcome"], got["reason"] = "no output", str(why)
    except readers.Unreadable as why: got["outcome"], got["reason"] = "unreadable", str(why)
    if got["outcome"] == "not-run" or got["outcome"] in OURS: return got
    if arm in ("A0", "V0"):
        cut = cut_short(shown["facts"], r["seconds"]) if got["outcome"] == "ok" else None
        if cut: got["outcome"], got["reason"] = "cut short", f"stopped its own work: {cut}"
        shown = shown if got["outcome"] in ("ok", "cut short") else NOTHING; got["rows"] = verdicts(known, shown); got["count"] = tally(got["rows"]); got["facts"] = shown["facts"]
        got["form"] = run.hashlib.sha256(json.dumps([shown[k] for k in ("imports", "further", "unknown", "unread", "left_out", "changed")], sort_keys=True).encode()).hexdigest()
        paths = {p for c in shown["changed"] for p in (c["path"], c["old"]) if p} | {r[k] for r in shown["imports"] for k in ("from", "to")}
        if arm == "V0" and got["outcome"] == "ok": got["maps"] = [run.digest(p) for p in [folder / "desk/out/map.html"] if p.is_file()]
    else: paths = readers.paths_in(saved(folder, r["session"]["answer"]), sorted({f for s in known["sides"].values() for f in s["files"]})) if got["outcome"] == "ok" else set()
    return {**got, "named": named(paths, pr, known)}


# ---- all runs ----

def middle(values):
    """Median, smallest and largest."""
    values = [v for v in values if v is not None]; return [statistics.median(values), min(values), max(values)] if values else None


def same(runs, arm):
    """Is the output the same on each run? For arrows: how many occur in every run, in any run, and how many cannot be compared."""
    good = [r for r in runs if r["outcome"] == "ok"]
    if len(good) < 2: return None
    if arm in ("A0", "V0"): return len({r["form"] for r in good}) == 1
    if arm == "V1": return len({json.dumps(r["maps"]) for r in good}) == 1
    sets = [{a for a in map(arrow, r["arrows"]) if a} for r in good]
    return {"every": len(set.intersection(*sets)), "any": len(set.union(*sets)), "no_file": sum(arrow(a) is None for r in good for a in r["arrows"])}


def collect(out, truths, partial=False, first_pair=False):
    out = Path(out).resolve(); plan = json.loads((out / "PLAN.json").read_text())
    if run.digest(Path(truths) / "SHA256.txt") != plan["frozen"].get("truth"): raise Stop(f"{truths} is not the truth that was written before these runs")
    known = {p["id"]: truth.load(truths, p["id"]) for p in plan["prs"]}
    for p in plan["prs"]:
        if [known[p["id"]][s] for s in SIDES] != [p[s] for s in SIDES]: raise Stop(f"{p['id']}: the truth is about other commits than the runs")
    arms = ("A0", "V0") if first_pair else tuple(run.ARMS); runs = [one_run(out, plan, c, known[c["pr"]]) for c in plan["cells"] if c["arm"] in arms]; missing = [r for r in runs if r["outcome"] in OURS]
    if missing and not partial: raise Stop(f"{len(missing)} of {len(runs)} runs have no result, the first is {missing[0]['pr']} {missing[0]['arm']} run {missing[0]['run']}: {missing[0]['outcome']} {missing[0]['reason']}")
    of = lambda arm, pr=None: [r for r in runs if r["arm"] == arm and pr in (None, r["pr"])]
    doc = {"schema": "h2h.results/0", "scored": plan["scored"], "complete": not missing, "arms": arms, "written": run.now(), "settings": plan["settings"], "machine": plan["machine"], "amendment_commit": plan["amendment_commit"], "approved_by": plan["approved_by"],
           "frozen": plan["frozen"], "judges": {i: k["judges"] for i, k in known.items()}, "prs": [{k: p.get(k) for k in ("id", "url", "base", "head", "languages")} | {"changed": len(p["paths"])} for p in plan["prs"]], "cells": {}, "total": {}, "runs": runs}
    for p in plan["prs"]:
        for arm in run.ARMS:
            mine = of(arm, p["id"]); good = [r for r in mine if r["outcome"] == "ok"]; ends = [r["outcome"] for r in mine]
            if not mine: continue
            cell = {"runs": len(mine), "ends": {e: ends.count(e) for e in dict.fromkeys(ends)}, "reasons": sorted({r["reason"] for r in mine if r["reason"]}), "seconds": middle([r["seconds"] for r in good]), "same": same(mine, arm)}
            facts = next((r["facts"] for r in good if r.get("facts")), None)
            if arm == "V0": cell["two_steps"] = [len(set(facts["two_steps"]) & set(known[p["id"]]["two_steps"])), len(known[p["id"]]["two_steps"])] if facts else None
            if arm == "A0": cell["calls_into_the_change"] = facts["calls_into_the_change"]["head"] if facts else None
            if arm in ("A0", "V0"): cell["count"] = {k: middle([r["count"][k] for r in mine if "count" in r]) for k in ("exist", *WORDS)} if any("count" in r for r in mine) else None
            else: cell["tokens"] = {k: middle([r["tokens"][k] for r in good]) for k in run.FIELDS}
            for k in ("changed", "importers"): cell[k] = None if not (some := [r["named"][k] for r in mine if r.get("named") and r["named"][k]]) else [*middle([n for n, _ in some]), some[0][1]]
            if arm == "V1": cell["same_map_as_V0"] = bool(good) and all(set(r["maps"]) & {m for v in of("V0", p["id"]) for m in v.get("maps", [])} for r in good)
            doc["cells"].setdefault(p["id"], {})[arm] = cell
    both = [p["id"] for p in plan["prs"] if all(any("count" in r for r in of(a, p["id"])) for a in ("A0", "V0"))]; doc["both_ran"] = both
    for arm in ("A0", "V0"):
        sums = {}
        for r in of(arm):
            if r["pr"] in both and "count" in r: sums.setdefault(r["run"], []).append(r["count"])
        whole = [s for s in sums.values() if len(s) == len(both)]  # a run number without a result in one pull request has no total
        doc["total"][arm] = {k: middle([sum(c[k] for c in s) for s in whole]) for k in ("exist", *WORDS)} if both and whole else None
    return doc, known


def not_judged(doc, known):
    """Each pair that counts for nobody: what the judges say, and what each tool shows in its first run that worked."""
    out = [["pull request", "side", "importing file", "changed file", "judges", "A0 shows", "V0 shows"]]
    for p in doc["prs"]:
        sides = known[p["id"]]["sides"]; first = {arm: next((x["rows"] for x in doc["runs"] if (x["pr"], x["arm"], x["outcome"]) == (p["id"], arm, "ok")), None) for arm in ("A0", "V0")}
        said = {arm: {tuple(r[:3]): r for r in rows or ()} for arm, rows in first.items()}; disputed = {(s, a, b): rows for s in SIDES for a, b, rows in sides[s]["disputed"]}
        def shows(arm, pair):
            row = said[arm].get(pair); return "no run that worked" if first[arm] is None else "nothing" if not row or not row[4] else f"line {row[5]}" if row[5] else "yes, without a line"
        for pair in sorted(disputed.keys() | {k for rows in said.values() for k, r in rows.items() if r[3] == "not judged"}):
            why = "; ".join(f"line {line} {spec}: {one or 'nothing'} or {two or 'nothing'}" for line, spec, one, two in disputed.get(pair, ())) or ("syntax error in the importing file" if pair[1] in sides[pair[0]]["errors"] else "no judge reads the importing file")
            out.append([p["id"], *pair, why, shows("A0", pair), shows("V0", pair)])
    return out


# ---- the page ----

def number(value): return f"{value:g}" if isinstance(value, (int, float)) and value < 1e5 else f"{value:,.0f}"
def spread(m, none="not run"): return none if m is None else number(m[0]) if m[1] == m[2] else f"{number(m[0])} ({number(m[1])} to {number(m[2])})"
def table(head, rows): return ["| " + " | ".join(head) + " |", "|" + "---|" * len(head), *("| " + " | ".join(str(c).replace("|", "\\|") for c in r) + " |" for r in rows), ""]


def page(doc):
    names, prs = run.ARMS, [p["id"] for p in doc["prs"]]; cells = doc["cells"]; out = ["# Archify and veryn on the same pull requests", ""]
    if not doc["scored"]: out += ["**PILOT on made-up repositories. This is no result, it only shows that the programs work.**", ""]
    if not doc["complete"]: out += ["**NOT COMPLETE. Some runs have no result yet, so no number here is final.**", ""]
    if len(doc["arms"]) < len(names): out += [f"**Only {' and '.join(doc['arms'])} are on this page. The runs with an agent are not scored here.**", ""]
    s = doc["settings"]; out += [f"Archify {s['archify']['version']} (`{s['archify']['commit'][:12]}`), {s['veryn_version']} (`{s['veryn']['commit'][:12]}`), Claude Code {s['claude']['version']} with {s['claude']['model']}, effort {s['claude']['effort']}. {doc['machine']['os']}, {doc['machine']['arch']}. Written {doc['written']}. The rules are in RUBRIC.md, all numbers in RESULTS.json.", ""]
    out += ["## Every run", "", *table(["Pull request", "Arm", "Runs", "How they ended", "Reasons"], [[p, f"{a} {names[a]}", c["runs"], ", ".join(f"{n} {e}" for e, n in c["ends"].items()), "; ".join(c["reasons"]) or ""] for p in prs for a, c in cells[p].items()])]
    line = lambda p, a, c: [p, names[a].split(",")[0], *(["not run"] * 9 if c is None else [spread(c[k]) for k in ("exist", *WORDS)])]
    out += ["## Imports that lead into the change, without a model", "", f"Median of the runs, with the range where they differ. The total has only the {len(doc['both_ran'])} pull requests in which both tools ran.", "",
            *table(["Pull request", "Tool", "exist", *WORDS], [line(p, a, cells[p][a]["count"]) for p in prs for a in ("A0", "V0") if a in cells[p]] + [line("**total**", a, doc["total"][a]) for a in ("A0", "V0") if doc["total"][a]])]
    part = lambda m: "not judged" if m is None else f"{spread(m[:3])} of {m[3]}"
    out += ["## Files that the output names", "", *table(["Pull request", "Arm", "Changed files", "Files that import one of them"], [[p, f"{a} {names[a]}", "not run" if c["changed"] is None else part(c["changed"]), "not run" if c["changed"] is None else part(c["importers"])] for p in prs for a, c in cells[p].items()])]
    def again(a, c):
        if c["same"] is None: return "fewer than two runs that worked"
        if a == "A1": return f"{c['same']['every']} of {c['same']['any']} arrows in every run, {c['same']['no_file']} without a file not compared"
        return "yes" if c["same"] else "no"
    out += ["## Time, tokens, and whether each run gives the same", "", "Only runs that ended with ok. A0 and V0 call no model, that is how they are built.", "",
            *table(["Pull request", "Arm", "Seconds", "Worked", "Same on each run", "Tokens read", "Tokens written", "From the cache", "To the cache"],
                   [[p, f"{a} {names[a]}", spread(c["seconds"], "none"), f"{c['ends'].get('ok', 0)} of {c['runs']}", again(a, c), *(["none, no model"] * 4 if "tokens" not in c else [spread(c["tokens"][k], "none") for k in ("input", "output", "cache_read", "cache_write")])] for p in prs for a, c in cells[p].items()])]
    side = lambda p, a, k: cells[p].get(a, {}).get(k)
    out += ["## Beside, not scored", "", "Archify's list for a change holds direct users only, by its own words (`transitiveImpact: not-computed`). Its module graph has the other imports, so a person can follow them there. veryn does not read function calls.", "",
            *table(["Pull request", "Files two steps away that veryn names", "Function calls into the change that Archify finds"], [[p, "no run that worked" if side(p, "V0", "two_steps") is None else "{} of {}".format(*side(p, "V0", "two_steps")), "no run that worked" if side(p, "A0", "calls_into_the_change") is None else side(p, "A0", "calls_into_the_change")] for p in prs])]
    maps = [p for p in prs if "V1" in cells[p]]; out += ["## Is the map that the agent saved the map that veryn saves alone?", "", *table(["Pull request", "Same file, byte for byte"], [[p, "yes" if cells[p]["V1"]["same_map_as_V0"] else "no, or no map"] for p in maps])] if maps else []
    return "\n".join(out)


def main(argv=None):
    p = argparse.ArgumentParser(description="Count what each tool found."); p.add_argument("runs"); p.add_argument("truth"); p.add_argument("folder"); p.add_argument("--partial", action="store_true"); p.add_argument("--first-pair", action="store_true"); a = p.parse_args(argv); out = Path(a.folder)
    if out.exists(): raise Stop(f"{out} exists already, name a new folder")
    doc, known = collect(a.runs, a.truth, a.partial, a.first_pair); lines = not_judged(doc, known); out.mkdir()
    run.save(out / "RESULTS.json", doc); (out / "RESULTS.md").write_text(page(doc)); (out / "NOT-JUDGED.tsv").write_text("".join("\t".join(map(str, r)) + "\n" for r in lines)); print(out / "RESULTS.md")


if __name__ == "__main__":
    try: main()
    except Stop as why: sys.exit(f"stopped: {why}")
