"""Judge for Java: which file does an import statement name? Nothing is compiled or run.

usage: judge_java.py <copy of the repository> <out.tsv>
Writes the same columns as judge_ts.cjs, and <out.tsv>.read.json with the files that it read. It is our own program, because the
machine of the comparison has no Java. It reads package, import and the names of the top-level types, and nothing else:
it does not see a syntax error.

form      import (one type), static (a member of a type), wildcard (all types inside of one type),
          other:same-package, other:package, other:qualified (a type is used without a statement that names it)
status    file, or file? if two files of the repository declare the same type, or outside
An import of a whole package names no file. What the file uses of that package is written as other:package."""
import json, os, re, subprocess, sys

NAME = r"[A-Za-z_$][\w$]*"
PATH = rf"{NAME}(?:\s*\.\s*{NAME})*"


def blank(text):
    """The same text with spaces for comments, strings and characters. Every line keeps its number."""
    token = re.compile(r'//[^\n]*|/\*.*?(?:\*/|\Z)|"""(?:\\.|[^\\])*?(?:"""|\Z)|"(?:\\.|[^"\\\n])*"?|\'(?:\\.|[^\'\\\n])*\'?', re.S)
    return token.sub(lambda m: re.sub(r"[^\n]", " ", m[0]), text)


def outside(text):
    """The same text with spaces for everything inside of braces."""
    out, depth = [], 0
    for c in text:
        if c == "}": depth = max(0, depth - 1)
        out.append(c if depth == 0 or c == "\n" else " ")
        if c == "{": depth += 1
    return "".join(out)


def tight(path): return re.sub(r"\s", "", path)


class Unit:
    def __init__(self, path, text):
        self.path, self.text = path, blank(text); top = outside(self.text)
        found = re.search(rf"\bpackage\s+({PATH})\s*;", top); self.package = tight(found[1]) if found else ""
        self.types = re.findall(rf"\b(?:class|interface|enum|record)\s+({NAME})", top)
        self.imports, end = [], 0
        for m in re.finditer(rf"\bimport\s+(static\s+)?({PATH})(\s*\.\s*\*)?\s*;", top):
            self.imports.append({"static": bool(m[1]), "name": tight(m[2]), "all": bool(m[3]), "first": self.line(m.start()), "last": self.line(m.end() - 1)}); end = m.end()
        self.body = re.sub(r"[^\n]", " ", self.text[:end]) + self.text[end:]
    def line(self, at): return self.text.count("\n", 0, at) + 1
    def uses(self, word):
        """The first line below the imports that has the word, not as a part of a longer name or path."""
        m = re.search(rf"(?<![\w$.]){re.escape(word)}(?![\w$])", self.body); return self.line(m.start()) if m else None


def judge(units):
    types = {}
    for u in units:
        for t in u.types: types.setdefault(f"{u.package}.{t}" if u.package else t, []).append(u.path)
    packages = {u.package for u in units if u.package}; rows = []
    def declared(name):
        """The files that declare the type, or the outermost type around it, that the name begins with."""
        parts = name.split(".")
        for n in range(len(parts), 0, -1):
            if ".".join(parts[:n]) in types: return types[".".join(parts[:n])]
        return []
    for u in units:
        named, whole = set(), {u.package}
        for i in u.imports:
            files = declared(i["name"])  # of a member too, its name begins with the type
            spec = i["name"] + (".*" if i["all"] else "")
            if not i["static"] and not i["all"]: named.add(i["name"].rpartition(".")[2])
            if i["all"] and not i["static"] and i["name"] in packages: whole.add(i["name"])
            form = "static" if i["static"] else "wildcard" if i["all"] else "import"
            for f in files or [""]: rows.append((u.path, i["first"], i["last"], i["first"], form, spec, "file?" if len(files) > 1 else "file" if files else "outside", f))
        for full, files in types.items():
            package, _, simple = full.rpartition(".")
            form, line = ("other:same-package" if package == u.package else "other:package", u.uses(simple)) if package in whole and simple not in named else (None, None)
            if line is None and package: form, line = "other:qualified", u.uses(full)
            if line is not None:
                for f in files: rows.append((u.path, line, line, line, form, full, "file?" if len(files) > 1 else "file", f))
    return [r for r in rows if r[0] != r[7]]


def main(repo, out):
    top = os.path.realpath(repo); listed = subprocess.run(["git", "-C", top, "ls-files", "-z"], check=True, capture_output=True).stdout
    paths = [p for p in map(os.fsdecode, listed.split(b"\0")) if p.endswith(".java") and os.path.isfile(os.path.join(top, p)) and not os.path.islink(os.path.join(top, p))]
    units = [Unit(p, open(os.path.join(top, p), encoding="utf-8", errors="replace").read()) for p in sorted(paths)]; rows = judge(units)
    with open(out, "x") as f: f.writelines("\t".join([*map(str, r), "", ""]) + "\n" for r in rows)
    with open(out + ".read.json", "x") as f: json.dump({"program": "judge_java.py", "read": [u.path for u in units], "errors": []}, f)
    print(f"{len(units)} files, {len(rows)} rows")


if __name__ == "__main__": main(*sys.argv[1:3])
