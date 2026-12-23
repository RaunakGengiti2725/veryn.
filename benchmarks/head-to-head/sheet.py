#!/usr/bin/env python3
"""Let two raters judge the arrows that an agent drew, by the rules of RUBRIC.md.

    python3 -I sheet.py make   <RESULTS.json of score.py> <folder of truth.py> <new folder>
    python3 -I sheet.py result <that folder> <folder of the repositories> --rater "<who>=<filled sheet>" (two or three times)

make writes SHEET.tsv, which each rater fills in alone, and KEY.json, which no rater may see: it says which rows we made up.
A rater writes into the last four columns: the word (supported, contradicted or cannot tell), file, line and a note. result refuses a
sheet with an unknown word, without a file and line for the first two words, or with a line that does not exist."""
import argparse, json, random, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from fetch_prs import Stop, git  # noqa: E402
import run, score, truth  # noqa: E402

SEED = 20261224  # fixed before the runs, so nobody can try until the order suits
WORDS = ("supported", "contradicted", "cannot tell")
GIVEN = ("row", "pull request", "from", "files of from", "to", "files of to", "what the arrow says", "kind of picture", "change", "sources that the picture gives")
ASKED = ("word", "file", "line", "note")
ONE_OF = 10


def flat(value): return " ".join(str(value).split())


def reach(graph, start):
    """Every file that the given ones reach over any number of imports."""
    seen, todo = set(start), list(start)
    while todo:
        for b in graph.get(todo.pop(), ()):
            if b not in seen: seen.add(b); todo.append(b)
    return seen


def strangers(known, boxes, drawn):
    """Pairs of boxes between whose files the judges found no chain of imports, and between which no picture has an arrow."""
    graph, judged = {}, set()
    for side in known["sides"].values():
        judged |= set(side["read"]) - set(side["errors"])
        for a, b in side["graph"]: graph.setdefault(a, set()).add(b)
    good = [b for b in boxes if b[1] and set(b[1]) <= judged]; far = {b: reach(graph, b[1]) for b in good}
    return [(a, b) for a in good for b in good if a != b and not far[a] & set(b[1]) and not far[b] & set(a[1]) and (a[1], b[1]) not in drawn and (b[1], a[1]) not in drawn]


def make(results, truths, out):
    doc, out, dice = json.loads(Path(results).read_text()), Path(out), random.Random(SEED); rows = []
    if out.exists(): raise Stop(f"{out} exists already, name a new folder")
    for p in doc["prs"]:
        runs = [r for r in doc["runs"] if (r["pr"], r["arm"], r["outcome"]) == (p["id"], "A1", "ok")]
        if not runs: continue
        real = min(runs, key=lambda r: r["run"]); ends = lambda a, e: (a[e], tuple(a[f"{e}_files"]))
        rows += [{"pr": p["id"], "run": real["run"], "made_up": False, **{k: a[k] for k in ("id", "from", "to", "from_files", "to_files", "relation", "kind", "change", "cites")}} for a in real["arrows"]]
        boxes = sorted({ends(a, e) for a in real["arrows"] for e in ("from", "to")}); drawn = {(tuple(a["from_files"]), tuple(a["to_files"])) for r in runs for a in r["arrows"]}
        pairs = strangers(truth.load(truths, p["id"]), boxes, drawn); want = min(len(pairs), round(len(real["arrows"]) / (ONE_OF - 1)))
        # The words and the sources come from a real arrow of the same picture, so that nothing but the code gives the row away.
        for a, b in dice.sample(pairs, want):
            words = dice.choice(real["arrows"]); rows.append({"pr": p["id"], "run": real["run"], "made_up": True, "id": f"like {words['id']}", "from": a[0], "to": b[0], "from_files": list(a[1]), "to_files": list(b[1]), **{k: words[k] for k in ("relation", "kind", "change", "cites")}})
    if not rows: raise Stop("no run of the agent has an arrow")
    dice.shuffle(rows); out.mkdir(); lines = ["\t".join((*GIVEN, *ASKED))]
    for n, r in enumerate(rows, 1):
        cites = "; ".join(f"{c['path']}:{c['line']}" + (f"-{c['end']}" if c["end"] != c["line"] else "") + (" before the change" if c["side"] == "base" else "") for c in r["cites"])
        lines.append("\t".join(map(flat, (n, r["pr"], r["from"], ", ".join(r["from_files"]) or "none", r["to"], ", ".join(r["to_files"]) or "none", r["relation"], r["kind"], r["change"] or "none", cites or "none"))) + "\t" * len(ASKED))
    (out / "SHEET.tsv").write_text("\n".join(lines) + "\n"); run.save(out / "KEY.json", {"schema": "h2h.key/0", "seed": SEED, "sheet_sha256": run.digest(out / "SHEET.tsv"), "prs": doc["prs"], "rows": rows})
    print(f"{len(rows)} rows, {sum(r['made_up'] for r in rows)} of them made up"); return rows


def filled(path, key, size):
    """The words of one rater. size tells how many lines a file has on one side, or None."""
    lines = Path(path).read_text("utf-8").splitlines(); head, wrong, out = lines[0].split("\t"), [], []
    if tuple(head) != (*GIVEN, *ASKED) or len(lines) != len(key["rows"]) + 1: raise Stop(f"{path}: not this sheet, it has other columns or another number of rows")
    for n, (line, row) in enumerate(zip(lines[1:], key["rows"]), 1):
        cells = line.split("\t"); cells += [""] * (len(head) - len(cells)); told = dict(zip(head, cells)); word = told["word"].strip().lower()
        if told["row"] != str(n) or told["pull request"] != row["pr"] or told["from"] != flat(row["from"]) or told["to"] != flat(row["to"]): wrong.append(f"row {n} was moved or changed"); continue
        if word not in WORDS: wrong.append(f"row {n} has the word {told['word']!r}"); continue
        if word != "cannot tell":
            sizes = [s for s in (size(row["pr"], side, told["file"].strip()) for side in score.SIDES) if s]
            if not told["line"].strip().isdigit() or not any(1 <= int(told["line"]) <= s for s in sizes): wrong.append(f"row {n}: {told['file']}:{told['line']} does not exist"); continue
        out.append({"word": word, "file": told["file"].strip(), "line": told["line"].strip(), "note": told["note"].strip()})
    if wrong: raise Stop(f"{path}: " + "; ".join(wrong[:20]) + (f" and {len(wrong) - 20} more" if len(wrong) > 20 else ""))
    return out


def kappa(one, two):
    """Cohen's kappa. None if both used one and the same word everywhere, because then it is not defined."""
    n = len(one)
    if not n: return None
    same = sum(a == b for a, b in zip(one, two)) / n; luck = sum((one.count(w) / n) * (two.count(w) / n) for w in WORDS)
    return None if luck == 1 else (same - luck) / (1 - luck)


def result(folder, data, raters):
    folder, data = Path(folder), Path(data).resolve(); key = json.loads((folder / "KEY.json").read_text()); known = {}
    if run.digest(folder / "SHEET.tsv") != key["sheet_sha256"]: raise Stop("SHEET.tsv is not the sheet that make wrote")
    if len(raters) not in (2, 3): raise Stop("two raters, and a third one where they differ")
    place = {p["id"]: p for p in key["prs"]}; kind = "pilot" if (data / "TRUTH.json").exists() else "plan"; home = {r["id"]: data / r["folder"] for r in run.changes(kind, data)}
    def size(pr, side, name):
        if (pr, side, name) not in known:
            try: known[pr, side, name] = len(git("show", f"{place[pr][side]}:{name}", cwd=home[pr]).splitlines()) if name else None
            except Stop: known[pr, side, name] = None
        return known[pr, side, name]
    names, sheets = [n for n, _ in raters], [filled(path, key, size) for _, path in raters]; real = [i for i, r in enumerate(key["rows"]) if not r["made_up"]]; fake = [i for i, r in enumerate(key["rows"]) if r["made_up"]]
    def final(i):
        a, b = sheets[0][i]["word"], sheets[1][i]["word"]
        return a if a == b else sheets[2][i]["word"] if len(sheets) == 3 else "raters differ"
    def counted(say, words):
        """The words for the arrows that are not made up, for each pull request and in total."""
        by = {}
        for i in real: by.setdefault(key["rows"][i]["pr"], []).append(say(i))
        return {"arrows": {pr: {w: v.count(w) for w in words} for pr, v in by.items()}, "total": {w: sum(v.count(w) for v in by.values()) for w in words}}
    def shown(count): return score.table(["Pull request", "Arrows", *count["total"]], [[pr, sum(c.values()), *c.values()] for pr, c in count["arrows"].items()] + [["**total**", len(real), *count["total"].values()]])
    doc = {"schema": "h2h.rated/0", "raters": names, "sheet_sha256": key["sheet_sha256"], "filled_sha256": [run.digest(p) for _, p in raters], "kappa": kappa(*([s[i]["word"] for i in real] for s in sheets[:2])),
           "agree": [sum(sheets[0][i]["word"] == sheets[1][i]["word"] for i in real), len(real)], **counted(final, (*WORDS, "raters differ")), "second_alone": counted(lambda i: sheets[1][i]["word"], WORDS),
           "made_up": {n: {w: sum(s[i]["word"] == w for i in fake) for w in WORDS} for n, s in zip(names, sheets)}, "rows": [{**r, "final": final(i), "said": [s[i] for s in sheets]} for i, r in enumerate(key["rows"])]}
    k = "not defined, both used one word only" if doc["kappa"] is None else f"{doc['kappa']:.2f}"
    page = ["# The arrows that the agent drew for Archify", "", "The first run of each pull request that worked. The sheet was not blind: the raters knew that the arrows come from Archify.", "", f"Raters: {'; '.join(names)}. The first two agree on {doc['agree'][0]} of {doc['agree'][1]} arrows, Cohen's kappa {k}.", "",
            *shown(doc), f"The same arrows by the words of {names[1]} alone:", "", *shown(doc["second_alone"]),
            f"{len(fake)} more rows were made up by us: arrows between boxes whose files have no chain of imports. What each rater said about them:", "", *score.table(["Rater", *WORDS], [[n, *(c[w] for w in WORDS)] for n, c in doc["made_up"].items()])]
    run.save(folder / "RATED.json", doc); (folder / "RATED.md").write_text("\n".join(page)); print(folder / "RATED.md"); return doc


def main(argv=None):
    p = argparse.ArgumentParser(description="Let two raters judge the arrows that an agent drew."); s = p.add_subparsers(dest="what", required=True)
    q = s.add_parser("make"); q.add_argument("results"); q.add_argument("truth"); q.add_argument("folder")
    q = s.add_parser("result"); q.add_argument("folder"); q.add_argument("data"); q.add_argument("--rater", action="append", default=[]); a = p.parse_args(argv)
    if a.what == "make": return make(a.results, a.truth, a.folder)
    if any("=" not in r for r in a.rater): raise Stop('name each rater as "<who>=<file>"')
    result(a.folder, a.data, [tuple(r.rsplit("=", 1)) for r in a.rater])


if __name__ == "__main__":
    try: main()
    except Stop as why: sys.exit(f"stopped: {why}")
