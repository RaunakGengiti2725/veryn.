"""Reads the output of each tool into one neutral form, so that all of them are scored by the same code.

A picture that an agent drew (archify_pack) is {"tool", "nodes", "edges", "files", "facts"}.
  node  {"id", "label", "files", "change", "note"}
  edge  {"id", "kind", "relation", "from", "to", "from_files", "to_files", "change", "cites", "views"}
        from and to are labels, cites is a list of {"path", "line", "end", "side"}
  files every repository path that the output names
A list of parsed imports (archify_analysis, veryn) is
{"tool", "imports", "further", "unknown", "unread", "read", "changed", "facts"}.
  imports  {"side", "from", "to", "line", "kind"}, one row for each side, file and target, where the target is a file of
           the change. The paths are those of that side, so a renamed file has its old path at the base. line is None
           where the tool shows no line for that side. kind is import, or passage for a package file on the way
  further  the same rows for targets that did not change
  unknown  {"side", "path", "line", "reason"}, an import of which the tool says that it does not know the target
  unread   {"side", "path", "reason"}, a file of which the tool says that it did not read it, or not all of it
  left_out the patterns of file names that the tool says it leaves out, see leaves_out
  read     the files that the tool did read on each side, or None if it does not say
  changed  {"path", "old", "change"} as the tool sees the change
side is base or head. Anything a reader does not know is an error with a reason. It is never dropped, because a missing
arrow would look like a correct one. The fields follow Archify v3.4.0 (schemas/*.schema.json, pr/build.mjs,
modules/code-analysis/schemas/raw-facts.schema.json, overlay/page.mjs and overlay/pull-request.mjs there) and the
report of "veryn check --json"."""
import functools, json, re
from pathlib import Path

SIDES = ("base", "head")


class Unreadable(Exception):
    """The output is not in the form this reader was written for. That is our fault until somebody shows that it is not."""


class NoOutput(Unreadable):
    """The tool ended and left no result. That is a result of the tool."""


def careful(read):
    """A field that is missing or has another type is an unreadable output, not a fault of the harness."""
    @functools.wraps(read)
    def inner(*args, **more):
        try: return read(*args, **more)
        except (KeyError, TypeError, AttributeError, IndexError, ValueError) as why:
            raise Unreadable(f"{read.__name__}: not the form this reader knows, {type(why).__name__}: {why}") from why
    return inner


def load(path):
    try: return json.loads(Path(path).read_text("utf-8"))
    except (OSError, ValueError) as why: raise Unreadable(f"{path}: {why}") from None


def one_of(value, known, what):
    if value not in known: raise Unreadable(f"unknown {what} {value!r}")
    return known[value] if isinstance(known, dict) else value


# type of diagram: (field of the boxes, their name, field of the arrows)
SHAPES = {"architecture": ("components", "label", "connections"), "workflow": ("nodes", "label", "edges"),
          "sequence": ("participants", "label", "messages"), "dataflow": ("nodes", "label", "flows"),
          "lifecycle": ("states", "label", "transitions"), "erd": ("entities", "label", "relationships"),
          "class": ("types", "label", "relationships"), "tree": ("nodes", "label", None),
          "waterfall": ("spans", "name", None), "timeline": ("events", "title", None)}
CHANGES = (None, "added", "modified", "removed", "unchanged")


def cites(rows, change):
    """Archify checks a removed element at the base and everything else at the head."""
    side = "base" if change == "removed" else "head"
    return [{"path": r["path"], "line": r.get("line"), "end": r.get("end_line") or r.get("line"), "side": side} for r in rows or []]


def diagram(doc, view):
    """Boxes and arrows of one Archify diagram."""
    kind = one_of(doc.get("diagram_type"), tuple(SHAPES), f"type of diagram in {view}:")
    boxes, name, arrows = SHAPES[kind]
    nodes, edges = {}, []
    for b in doc[boxes]:
        if b["id"] in nodes: raise Unreadable(f"{view}: two boxes with the id {b['id']}")
        nodes[b["id"]] = {"id": f"{view}/{b['id']}", "label": b[name], "files": sorted({s["path"] for s in b.get("sources", [])}),
                          "change": one_of(b.get("change"), CHANGES, f"change of a box in {view}:"), "note": b.get("sublabel") or b.get("subtitle") or ""}
    # An arrow of a tree or a waterfall is the "parent" of a box. A timeline has no arrows.
    drawn = doc.get(arrows, []) if arrows else [{"from": b["parent"], "to": b["id"], "label": "contains", "change": b.get("change")} for b in doc[boxes] if b.get("parent")]
    for a in drawn:
        for end in ("from", "to"):
            if a[end] not in nodes: raise Unreadable(f"{view}: an arrow leads to {a[end]!r}, which is no box")
        change = one_of(a.get("change"), CHANGES, f"change of an arrow in {view}:")
        words = [a.get("label"), a.get("kind"), f"{a['fromCardinality']} to {a['toCardinality']}" if "fromCardinality" in a else None, a.get("detail")]
        start, end = nodes[a["from"]], nodes[a["to"]]
        edges.append({"kind": kind, "relation": "; ".join(w for w in words if w) or "(no text on the arrow)", "from": start["label"], "to": end["label"],
                      "from_files": start["files"], "to_files": end["files"], "change": change, "cites": cites(a.get("citations"), change)})
    return list(nodes.values()), edges


def merge(edges, view, into):
    """The same arrow in two pictures is one claim. Its sources are kept from both."""
    for e in edges:
        key = json.dumps([e[k] for k in ("kind", "from", "to", "relation", "change")])
        if key not in into: into[key] = {"id": f"a{len(into) + 1}", **e, "views": [view]}; continue
        old = into[key]
        if view not in old["views"]: old["views"].append(view)
        old["cites"] += [c for c in e["cites"] if c not in old["cites"]]
        for end in ("from_files", "to_files"): old[end] = sorted({*old[end], *e[end]})


def paths_in(value, known):
    """Repository paths, and unique file names, that occur anywhere in the texts of an output."""
    text = json.dumps(value, ensure_ascii=False)
    names = {}
    for p in known: names.setdefault(p.rsplit("/", 1)[-1], []).append(p)
    out = {p for p in known if p in text and re.search(rf"(?<![\w/.-]){re.escape(p)}(?![\w/-])", text)}
    for word in set(re.findall(r"[\w.@\[\]()$+-]+\.\w+", text)):
        if len(names.get(word, [])) == 1: out.add(names[word][0])
    return out


def one_pack(folder, answer):
    """An agent may build its pack more than once. The pack that its answer names counts, otherwise the newest one.
    Returns the receipt, its folder, how many finished packs there are, and how this one was chosen."""
    folder, found, broken = Path(folder), [], 0
    for path in sorted(folder.rglob("pr-pack.receipt.json")):
        doc = load(path)
        if doc.get("kind") == "pr-pack-receipt" and doc.get("ok") is True: found.append((path.stat().st_mtime_ns, str(path), doc, path.parent))
        else: broken += 1
    if not found: raise NoOutput(f"{folder}: no receipt of a finished pack, {broken} of an unfinished one")
    def named(home):
        label = "/".join((folder.name, *home.relative_to(folder).parts))
        return re.search(rf"(?<![\w-]){re.escape(label)}/?(?:pr-pack[\w.-]*|views(?:/[\w.-]*)?)?(?![\w/-])", answer or "")
    told = [f for f in found if named(f[3])]
    how, chosen = ("only", found[0]) if len(found) == 1 else ("named", told[0]) if len(told) == 1 else ("newest", max(found, key=lambda f: f[:2]))
    return chosen[2], chosen[3], len(found), how


@careful
def archify_pack(folder, known=(), answer=""):
    """The pack that the agent built: pr-pack.receipt.json and views/<id>.json. The agent wrote its boxes and arrows."""
    receipt, home, packs, how = one_pack(folder, answer)
    nodes, edges, texts = [], {}, [receipt.get("title"), [[v["title"], v.get("caption")] for v in receipt["views"]]]
    for v in receipt["views"]:
        doc = load(home / "views" / f"{v['id']}.json"); texts.append(doc)
        if doc.get("diagram_type") != v["type"]: raise Unreadable(f"{v['id']}: the receipt says {v['type']}, the file {doc.get('diagram_type')}")
        some, drawn = diagram(doc, v["id"]); nodes += some; merge(drawn, v["id"], edges)
    page = home / "pr-pack.md"
    if page.is_file(): texts.append(page.read_text("utf-8"))
    cited = {f for n in nodes for f in n["files"]} | {c["path"] for e in edges.values() for c in e["cites"]}
    return {"tool": "archify-pr", "nodes": nodes, "edges": list(edges.values()), "files": sorted(cited | paths_in(texts, known)),
            "facts": {"views": [[v["id"], v["type"]] for v in receipt["views"]], "story": bool(receipt.get("story")), "base": receipt["revisions"]["baseSha"],
                      "head": receipt["revisions"]["headSha"], "verified": receipt["revisions"]["verified"], "packs": packs, "pack_chosen": how,
                      "pack": str(home.relative_to(Path(folder))), "arrows_with_source": sum(bool(e["cites"]) for e in edges.values())}}


class Imports:
    """One row for each side, file and target. The first line counts, and an import counts before a passage."""
    def __init__(self, changed): self.changed, self.rows = set(changed), {}

    def add(self, side, start, to, line, kind):
        if start == to: return
        old = self.rows.get((side, start, to))
        if old is None or (kind, old["kind"]) == ("import", "passage"):
            self.rows[side, start, to] = {"side": side, "from": start, "to": to, "line": line, "kind": kind}
        elif kind == old["kind"] and None not in (line, old["line"]): old["line"] = min(line, old["line"])

    def split(self):
        rows = [self.rows[k] for k in sorted(self.rows)]
        return {"imports": [r for r in rows if r["to"] in self.changed], "further": [r for r in rows if r["to"] not in self.changed]}


def leaves_out(patterns):
    """Tells whether a path fits one of the patterns. The rules are those of Archify, core/glob.mjs."""
    parts = []
    for p in patterns:
        if set(p) & set("?{}\\"): raise Unreadable(f"a pattern of a kind that this reader does not know: {p!r}")
        parts.append("".join({"**/": "(?:.*/)?", "**": ".*", "*": "[^/]*"}.get(t, re.escape(t)) for t in re.split(r"(\*\*/|\*\*|\*)", p)))
    fits = re.compile("|".join(parts) or "(?!)"); return lambda path: fits.fullmatch(path) is not None


FORMS = {"static": "import", "dynamic": "import", "require": "import", "export": "import"}
STATUS = {"added": "added", "removed": "removed", "modified": "modified", "renamed": "renamed"}


@careful
def archify_analysis(folders, changed):
    """One or more runs of Archify's Code Analysis over two pinned commits, one for each language. Its imports are parsed.
    changed holds the paths of the change on both sides, from git and not from a tool. An unresolved import can be a
    package that is not in the repository. The facts do not say which of the two it is, so every one of them counts as
    said to be unknown, which is in favor of Archify. A file with a syntax error counts as not read, although Archify may show
    some of its imports, and the patterns of files that it leaves out count as if it had named each of these files."""
    table, unknown, read, seen, patterns = Imports(changed), {}, {s: set() for s in SIDES}, {}, set()
    facts = {"languages": [], "importers_counted": {}, "changed_definitions_with_callers": 0, "omitted_records": 0, "coverage": {},
             "calls_into_the_change": dict.fromkeys(SIDES, 0), "unresolved": {s: {} for s in SIDES}}
    skipped = {}
    for folder in map(Path, folders):
        top = folder / "analysis"
        if not (top / "view-context.json").is_file(): raise NoOutput(f"{folder}: no analysis was written")
        whole = load(top / "view-context.json")["run"]; view = whole.get("pullRequest")
        if not view: raise Unreadable(f"{folder}: this analysis does not compare two commits")
        patterns |= set(whole["exclude"])
        impact = view["impact"]; facts["languages"].append(folder.name); facts["omitted_records"] += impact["omitted"]; facts["coverage"][folder.name] = impact["coverage"]
        for r in impact["records"]:
            if r["kind"] == "known-importers": facts["importers_counted"][r["path"]] = facts["importers_counted"].get(r["path"], 0) + r["importers"]
            if r["kind"] == "known-users": facts["changed_definitions_with_callers"] += 1
        for c in view["changedFiles"]: seen[c["path"]] = {"path": c["path"], "old": c.get("previousPath"), "change": one_of(c["status"], STATUS, "status of a changed file")}
        for side, where in (("head", top), ("base", top / "base")):
            raw = load(where / "raw-facts.json"); one_of(raw.get("schema_version"), (1,), f"version of the facts in {where}:")
            read[side] |= {f["path"] for f in raw["files"]}
            for i in raw["imports"]:
                form = one_of(i["kind"], FORMS, f"kind of import in {where}:")
                if i["resolved"]: table.add(side, i["from"], i["to"], i["line"], "passage" if i.get("implicit") else form)
                else: unknown[side, i["from"], i["line"]] = {"side": side, "path": i["from"], "line": i["line"], "reason": f"not resolved: {i['specifier']}"}
            for reason, n in raw["unresolved"].items(): facts["unresolved"][side][reason] = facts["unresolved"][side].get(reason, 0) + n
            # A call without a file in its target stays inside its own file.
            facts["calls_into_the_change"][side] += sum(bool(c.get("target")) and c["target"].get("file", c["file"]) in table.changed - {c["file"]} for c in raw["calls"])
            for s in view["omitted"][side]: skipped[side, s["path"]] = {"side": side, "path": s["path"], "reason": f"skipped, mode {s['mode']}"}
            for s in raw.get("parse_errors") or []: skipped.setdefault((side, s["path"]), {"side": side, "path": s["path"], "reason": f"syntax error, {s['message']}"})
    return {"tool": "archify-analysis", **table.split(), "unknown": [unknown[k] for k in sorted(unknown)], "unread": [skipped[k] for k in sorted(skipped)], "left_out": sorted(patterns),
            "read": {s: sorted(read[s]) for s in SIDES}, "changed": [seen[k] for k in sorted(seen)], "facts": facts}


EDGE_SIDES = {"base": ("base",), "head": ("head",), "both": SIDES}
NODE_CHANGES = {"added": "added", "deleted": "removed", "modified": "modified", "renamed": "renamed", "none": None}
IMPORT_GAPS = ("ambiguous_import", "dynamic_import", "unresolved_import")
FILE_GAPS = ("limit", "not_read", "parse_error", "too_large")
# The graph of veryn has to end 0.25 seconds before the 17 seconds of its analysis are over, see crates/veryn-cli/src/check.rs. The report
# then names no stage. It gives the reason limit to every file that was not reached, and changed files are always among them, because
# they come last. A single file that the parser gave up on has the same reason, so score.py looks at the time of the run too.
GRAPH_SECONDS = 16.75


@careful
def veryn(report, changed):
    """The report of "veryn check --json". Its imports are parsed. An edge that is there on both sides has the line of
    the head only. A renamed file is one node with its new path, so its old path is put back for the base."""
    if not Path(report).is_file() or not Path(report).stat().st_size: raise NoOutput(f"{report}: no report was written")
    doc = load(report); one_of(doc.get("schema"), ("veryn.dossier/0",), "schema")
    graph = doc.get("graph")
    if not graph: raise Unreadable(f"{report}: no graph, not checked: {doc.get('not_checked')}")
    node = {n["id"]: n for n in graph["nodes"]}; table = Imports(changed)
    for n in graph["nodes"]: one_of(n["change"], NODE_CHANGES, "change of a file")
    def path(name, side): return node[name]["old_path"] or node[name]["path"] if side == "base" and name in node else node[name]["path"] if name in node else name
    for e in graph["edges"]:
        one_of(e["kind"], ("import", "passage"), "kind of edge"); there = one_of(e["side"], EDGE_SIDES, "side of an edge")
        if e["from"] not in node or e["to"] not in node: raise Unreadable(f"{report}: an edge without its node")
        for side in there: table.add(side, path(e["from"], side), path(e["to"], side), None if side == "base" and len(there) == 2 else e["line"], e["kind"])
    unknown, unread = [], []
    for u in graph["unknown"]:
        reason = one_of(u["reason"], IMPORT_GAPS + FILE_GAPS, "reason of a gap")
        for side in one_of(u["side"], EDGE_SIDES, "side of a gap"):
            row = {"side": side, "path": path(u["path"], side), "reason": reason}
            if reason in FILE_GAPS: unread.append(row)
            else: unknown.append({**row, "line": u["line"]})
    # veryn stops its own work after a time limit and says in which stage. If its analysis broke, the whole snapshot has a reason.
    cut = f"time limit during {doc['timeout_stage']}" if doc.get("timeout_stage") else f"nothing was checked, {doc['not_checked']['snapshot']}" if doc["not_checked"].get("snapshot") else None
    for g in doc["guard"]: unread.append({"side": one_of(g["side"], SIDES, "side of a guard"), "path": g["path"], "reason": g["reason"]})
    return {"tool": "veryn", **table.split(), "unknown": unknown, "unread": unread, "left_out": [], "read": None,
            "changed": [{"path": n["path"], "old": n["old_path"], "change": NODE_CHANGES[n["change"]]} for n in graph["nodes"] if NODE_CHANGES[n["change"]]],
            "facts": {"cut": cut, "limits": len({u["path"] for u in graph["unknown"] if u["reason"] == "limit"}), "counts": graph["counts"], "importers_incomplete": doc["importers_incomplete"], "not_checked": doc["not_checked"],
                      "one_step": sorted(n["path"] for n in graph["nodes"] if n["change"] == "none" and n["hop"] == 1),
                      "two_steps": sorted(n["path"] for n in graph["nodes"] if n["change"] == "none" and n["hop"] == 2),
                      "issues": [[i["kind"], i["at"]] for i in doc["issues"]]}}
