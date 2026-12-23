"""Made-up outputs of Archify for the tests, in the form that its own writers produce in v3.4.0: pr/build.mjs for the
receipt, modules/code-analysis/schemas/raw-facts.schema.json for the facts, overlay/page.mjs and overlay/pull-request.mjs
for the view. No program of Archify made them. They show that our side reads and counts correctly, and nothing about
Archify. What Archify really says about the pilot is measured by run.py."""
import json
from pathlib import Path

ENDS = {"ts": (".ts", ".tsx"), "py": (".py",), "java": (".java",)}
LEFT_OUT = ["**/node_modules/**", "**/dist/**", "**/target/**/*.java", "**/*.d.ts", "**/venv-*/**"]  # some of its own


def save(path, doc):
    path.parent.mkdir(parents=True, exist_ok=True); path.write_text(json.dumps(doc, indent=2, ensure_ascii=False) + "\n")


def facts(truth, side, language, drop=(), extra=(), calls=(), broken=()):
    """The facts of one side. drop holds (side, from, to) that are left out, extra holds whole import rows."""
    mine = lambda p: p.endswith(ENDS[language]); imports, files = [], set()
    for r in truth["imports"]:
        if r["side"] != side or not mine(r["from"]): continue
        files |= {r["from"], r["to"]}
        if (side, r["from"], r["to"]) in drop: continue
        imports.append({"from": r["from"], "to": r["to"], "specifier": "./" + r["to"], "kind": "static", "line": r["first"], "resolved": True,
                        **({"implicit": True} if r["kind"] == "passage" else {})})  # in Java a use of a type is a row like an import
    unknown = [u for u in truth["unknown"] if u["side"] == side and mine(u["from"])]
    files |= {u["from"] for u in unknown}
    kind = lambda u: "opaque" if "computed" in u["why"] else "external" if "package" in u["why"] else "unknown"
    imports += [{"from": u["from"], "specifier": {"opaque": "<computed>", "external": "react", "unknown": "./gone"}[kind(u)], "kind": "dynamic" if kind(u) == "opaque" else "static", "line": u["first"], "resolved": False} for u in unknown]
    imports += [e for e in extra if mine(e["from"])]
    return {"schema_version": 1, "repository": {"root": ".", "revision": truth[side], "baseRevision": truth["base"], "sourceKind": "git-tree", "snapshotId": "0" * 64,
                                                "url": None, "language": language, "adapter": "made up for a test"},
            "files": [{"path": p, "sourceText": "", "loc": 0, "role": "source"} for p in sorted(files)], "imports": imports, "symbols": [],
            "calls": [c for c in calls if mine(c["file"])], **({"parse_errors": [{"path": p, "message": "line 3: ')' expected."} for p in broken]} if broken else {}), "unresolved": {"outside": 0, **{k: sum(kind(u) == k for u in unknown) for k in ("external", "unknown", "opaque")}}}


def call(file, line, target=None, name="price"):
    """A call that leads into another file, into its own file (then its target has no file), or nowhere that is known."""
    row = {"file": file, "line": line, "column": 1, "endLine": line, "endColumn": 9}
    if target is None: return {**row, "resolution": "unresolved", "reason": "no-local-function-binding"}
    goal = {"name": name, "line": 2, "column": 1}
    return {**row, "resolution": "same-file-function", "target": goal} if target == file else {**row, "resolution": "imported-function", "target": {"file": target, **goal}}


def analysis(out, truth, language, drop=(), extra=(), calls=(), renames=(("src/old-name.ts", "src/new-name.ts"),), records=None, omitted=0, skipped=(), broken=()):
    """What "archify code-analysis prepare --base --head --out out" leaves in out/analysis."""
    top = Path(out) / "analysis"
    for side, where in (("head", top), ("base", top / "base")): save(where / "raw-facts.json", facts(truth, side, language, drop, extra, calls, [p for s, p in broken if s == side]))
    olds = {o: n for o, n in renames if o in truth["changed"]}; before = {r["to"] for r in truth["imports"] if r["side"] == "base"}; after = {r["to"] for r in truth["imports"] if r["side"] == "head"}
    changed = []
    for p in truth["changed"]:
        if p in olds: continue
        old = next((o for o, n in olds.items() if n == p), None)
        status = "renamed" if old else "removed" if p in before and p not in after else "modified"
        changed.append({"path": p, "previousPath": old, "status": status, "additions": None, "deletions": None})
    if records is None:
        tally = {}
        for r in truth["imports"]:
            if r["side"] == "head" and r["kind"] == "import" and r["to"] in truth["changed"] and r["from"].endswith(ENDS[language]): tally.setdefault(r["to"], set()).add(r["from"])
        records = [{"kind": "known-importers", "category": "architecture", "path": p, "rank": 4, "importers": len(who),
                    "locations": [{"side": "head", "file": p, "line": 1}, *({"side": "head", "file": w, "line": 1, "relation": "file-import", "unchanged": True} for w in sorted(who)[:5])]} for p, who in sorted(tally.items())]
    impact = {"comparison": {}, "records": records, "total": len(records) + omitted, "included": len(records), "omitted": omitted, "categories": {}, "findingIds": [],
              "coverage": {"limits": {"files": 32}, "work": {}, "runtime": "not-executed", "transitiveImpact": "not-computed"}}
    view = {"number": None, "title": "", "url": None, "repository": None, "scope": ".", "local": True, "componentDrift": None, "headSources": [], "simulation": False, "baseSHA": truth["base"],
            "headSHA": truth["head"], "targetBaseSHA": truth["base"], "changedFiles": changed, "impact": impact, "omitted": {"base": [], "head": list(skipped)}, "markdown": ""}
    save(top / "view-context.json", {"schema_version": 1, "mode": "standalone", "ir": None, "map": None, "inputs": {}, "run": {"pullRequest": view, "locale": "en", "openAnalysis": True, "exclude": LEFT_OUT}})
    (top / "repo.analysis.html").write_text("<!doctype html><title>made up</title>\n")
    return Path(out)


def box(name, *files, **more):
    return {"id": name.lower().replace(" ", "-"), "label": name, "type": "backend", **({"sources": [{"path": f, "line": 1} for f in files]} if files else {}), **more}


def pack(home, views, title="The change", ok=True, story=None):
    """views: {id: diagram}. A diagram has "diagram_type", its boxes and its arrows."""
    home = Path(home)
    for name, doc in views.items(): save(home / "views" / f"{name}.json", {"schema_version": 1, "meta": {"title": name}, **doc})
    (home / "pr-pack.md").write_text("<!-- archify:start -->\n" + title + "\n<!-- archify:end -->\n") if home.is_dir() else None
    save(home / "pr-pack.receipt.json", {"schemaVersion": 1, "ok": ok, "command": "pr build", "kind": "pr-pack-receipt", "title": title, "repository": None, "baseRef": "main", "headRef": "pr",
                                         "revisions": {"baseSha": "a" * 40, "headSha": "b" * 40, "verified": True}, "story": story, "assets": [],
                                         "views": [{"id": n, "title": n.title(), "caption": None, "type": d["diagram_type"]} for n, d in views.items()]})
    return home


def architecture(arrows, boxes): return {"diagram_type": "architecture", "components": boxes, "connections": arrows}
