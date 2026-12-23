#!/usr/bin/env python3
"""Make three small repositories whose imports are known in advance. Needs only git, no network.

    python3 -I make_pilot.py <new folder>

  shop/  TypeScript and Python in one change of 9 files: a rename, a deleted file that is still imported, a removed
         import, a file that depends on the change only through another file, and a weakened permission check. Beside the
         change: a file with a syntax error, a changed JSON file with an importer, and imports that lead nowhere here
  wide/  a change of 40 files, each with one importer that did not change
  clinic/  Java: one type imported alone, a type inside of it, a static member, a type that the change deletes, and three
         uses that no import statement names: in the same package, over an import of a whole package, by its full name
All have the branches main and pr. TRUTH.json says what is true in them. It comes from the same list that the files
are written from, so no parser had to read them, neither one of ours nor one of Archify.
The pilot shows that a run works and that the readers understand the output. It is never part of the result. Only the
four differences that the amendment names are shown on it, because each of them is about being able to do something at all.
The author and the date are fixed, so the commits have the same names on every machine."""
import argparse, json, sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from fetch_prs import Stop, git  # noqa: E402  the same git without any configuration of this machine

WHO = "Pilot <pilot@example.invalid> 1766400000 +0000"


class I:
    """An import: its text, the file it leads to, and package files that Python runs on the way."""
    def __init__(self, text, to, through=()): self.text, self.to, self.through, self.why = text, to, through, None


class U:
    """An import that leads to no file that can be named."""
    def __init__(self, text, why): self.text, self.to, self.through, self.why = text, None, (), why


class B:
    """A use of a type that no import statement names. what says how, in the words of truth.py."""
    def __init__(self, text, to, what): self.text, self.to, self.what = text, to, what


PACKAGE = "a package that is not in the repository"
DELETED = "the file was deleted by this change"
SAME = object()  # the file is the same after the change
GONE = None      # the file does not exist on this side
INIT = ("api/__init__.py",)
PRICE = ["export type Price = { cents: number };", "export function price(cents: number): Price {", "  return { cents };", "}"]
NAME = ['export const shop = "Corner shop";', "export const city = 'Lisbon';", "export const opened = 1998;", "export const country = 'Portugal';"]
GUARDED = ['import { requireProjectAdmin, requireLogin } from "./auth";', 'import { db } from "./db";', "export async function renameProject(user, projectId, name) {",
           "  const project = await db.loadProject(projectId);", "  await requireProjectAdmin(user, project);",
           '  await db.query("UPDATE projects SET name = $1 WHERE id = $2", [name, project.id]);', "}"]
POLICY = """schema_version = 0

[[entrypoint]]
match = { file = "src/projects.ts", export = "renameProject" }
principal = "param:0"

[[guard]]
callee = { import = "./auth", name = "requireProjectAdmin" }
kind = "async_throws"
establishes = { pred = "ProjectAdmin", args = ["arg:0", "arg:1"] }

[[guard]]
callee = { import = "./auth", name = "requireLogin" }
kind = "async_throws"
establishes = { pred = "Authenticated", args = ["arg:0"] }

[[implies]]
from = "ProjectAdmin(p, r)"
to = "Allowed(p, 'update', r)"

[[loader]]
callee = { import = "./db", name = "db", method = "loadProject" }
returns_row = { table = "projects", key_arg = 0 }

[[sink]]
callee = { import = "./db", name = "db", method = "query" }
sql_arg = 0
params_arg = 1
dialect = "postgres"

[sink.tables.projects]
key = "id"
action_for = { UPDATE = "update" }"""

GUARD_IMPORTS = [I(GUARDED[0], "src/auth.ts"), I(GUARDED[1], "src/db.ts")]
# path: (before, after)
SHOP = {
    "package.json": (['{ "name": "shop", "private": true, "type": "module", "dependencies": { "react": "19.0.0" } }'], SAME),
    "tsconfig.json": (['{ "compilerOptions": { "module": "esnext", "moduleResolution": "bundler", "jsx": "preserve", "resolveJsonModule": true, "paths": { "@/*": ["./src/*"] } }, "include": ["src"] }'], SAME),
    "policy.toml": (POLICY.split("\n"), SAME),
    # A changed file, and each way to import it.
    "src/price.ts": (PRICE, [*PRICE[:2], "  return { cents: Math.round(cents) };", PRICE[3]]),
    "src/cart.ts": ([I('import { price } from "./price";', "src/price.ts"), "export function total(items: number[]) {", "  return items.reduce((sum, item) => sum + price(item).cents, 0);", "}"], SAME),
    "src/labels.ts": (["// The import takes three lines.", I('import type {\n  Price,\n} from "./price";', "src/price.ts"), "export const label = (value: Price) => String(value.cents);"], SAME),
    "src/index.ts": ([I('export * from "./price";', "src/price.ts")], SAME),
    "src/lazy.ts": (["export async function later(cents: number) {", I('  const { price } = await import("./price");', "src/price.ts"), "  return price(cents);", "}"], SAME),
    "src/twice.ts": ([I('import type { Price } from "./price";', "src/price.ts"), I('import { price } from "./price";', "src/price.ts"), "export const free: Price = price(0);"], SAME),
    "src/price.test.ts": ([I('import { price } from "./price";', "src/price.ts"), "if (price(1).cents !== 1) throw new Error();"], SAME),
    # Two and three steps away from the change.
    "src/checkout.ts": ([I('import { total } from "./cart";', "src/cart.ts"), "export const checkout = (items: number[]) => total(items);"], SAME),
    "src/page.tsx": ([U('import { useState } from "react";', PACKAGE), I('import { checkout } from "@/checkout";', "src/checkout.ts"), "export const Page = () => <p>{checkout([useState(1)[0], 2])}</p>;"], SAME),
    # A changed file that is no source code, and a file with a syntax error.
    "src/rates.json": (['{ "standard": 19 }'], ['{ "standard": 20 }']),
    "src/rates.ts": ([I('import rates from "./rates.json";', "src/rates.json"), "export const standard = rates.standard;"], SAME),
    "src/half.ts": ([I('import { price } from "./price";', "src/price.ts"), "export const half = (cents: number) => price(cents / 2"], SAME),
    # A renamed file, a deleted one, and an import that nobody can follow.
    "src/old-name.ts": (NAME, GONE),
    "src/new-name.ts": (GONE, NAME),
    "src/uses-name.ts": ([I('import { shop } from "./old-name";', "src/old-name.ts"), "export const title = shop;"], [I('import { shop } from "./new-name";', "src/new-name.ts"), "export const title = shop;"]),
    "src/legacy.ts": (["export const old = 1;"], GONE),
    "src/report.ts": ([I('import { old } from "./legacy";', "src/legacy.ts"), "export const report = old + 1;"], ["export const report = 2;"]),
    "src/broken.ts": ([I('import { old } from "./legacy";', "src/legacy.ts"), "export const broken = old;"], [U('import { old } from "./legacy";', DELETED), "export const broken = old;"]),
    "src/plugins.ts": ([U("export const load = (name: string) => import(name);", "the name is computed when the program runs")], SAME),
    # The permission check: before the change only an administrator of the project may rename it, after it everybody who is logged in.
    "src/auth.ts": (["export async function requireLogin(user) {}", "export async function requireProjectAdmin(user, project) {}"], SAME),
    "src/db.ts": (["export const db = {", "  async loadProject(id) {},", "  async query(sql, params) {},", "};"], SAME),
    "src/projects.ts": ([*GUARD_IMPORTS, *GUARDED[2:]], [*GUARD_IMPORTS, *GUARDED[2:4], "  await requireLogin(user);", *GUARDED[5:]]),
    # Python in the same change.
    "api/__init__.py": (['"""The api of the shop."""'], ['"""The api of the shop, second version."""']),
    "api/tax.py": (["RATE = 0.19", "", "", "def vat(cents):", "    return round(cents * RATE)"], ["RATE = 0.2", "", "", "def vat(cents):", "    return round(cents * RATE)"]),
    "api/invoice.py": ([I("from api.tax import vat", "api/tax.py", INIT), "", "", "def invoice(cents):", "    return cents + vat(cents)"], SAME),
    "api/routes.py": ([U("import os", PACKAGE), I("from .invoice import invoice", "api/invoice.py"), "", "", "def get(cents):", "    return invoice(cents), os.name"], SAME),
    "tests/test_tax.py": ([I("from api import tax", "api/tax.py", INIT), "", "", "def test_vat():", "    assert tax.vat(0) == 0"], SAME),
}
WIDE = {"package.json": (['{ "name": "wide", "private": true, "type": "module" }'], SAME)}
for n in range(1, 41):
    WIDE[f"src/part{n:02}.ts"] = ([f"export const part{n:02} = {n};"], [f"export const part{n:02} = {n + 100};"])
    WIDE[f"src/user{n:02}.ts"] = ([I(f'import {{ part{n:02} }} from "./part{n:02}";', f"src/part{n:02}.ts"), f"export const user{n:02} = part{n:02} + 1;"], SAME)

POM = '<project xmlns="http://maven.apache.org/POM/4.0.0"><modelVersion>4.0.0</modelVersion><groupId>example</groupId><artifactId>clinic</artifactId><version>1</version></project>'
JAVA, NAMED, PET, STRAY = "src/main/java/example/clinic/", *(f"src/main/java/example/clinic/{n}.java" for n in ("model/Named", "owner/Pet", "owner/Stray"))


def java(package, *parts): return [f"package example.clinic.{package};", "", *parts]


CLINIC = {
    "pom.xml": ([POM], SAME),
    # The change: two types, one with a type inside of it, and a third one that is deleted.
    NAMED: (java("model", "public class Named {", "  public static String tidy(String name) { return name; }", "}"), java("model", "public class Named {", "  public static String tidy(String name) { return name.trim(); }", "}")),
    PET: (java("owner", "import example.clinic.model.*;", "", "public class Pet {", "  public enum Kind { CAT, DOG }", B("  public Named name = new Named();", NAMED, "import of the whole package"), "}"),
          java("owner", "import example.clinic.model.*;", "", "public class Pet {", "  public enum Kind { CAT, DOG, BIRD }", B("  public Named name = new Named();", NAMED, "import of the whole package"), "}")),
    STRAY: (java("owner", "public class Stray {}"), GONE),
    # Import statements that name one type, a type inside of another one, and a static member.
    f"{JAVA}owner/Owner.java": (java("owner", U("import java.util.List;", PACKAGE), I("import example.clinic.model.Named;", NAMED), "", "public class Owner {", "  public Named name;", B("  public List<Pet> pets;", PET, "same package"), "}"), SAME),
    f"{JAVA}web/PetPage.java": (java("web", I("import example.clinic.owner.Pet;", PET), "", "public class PetPage {", "  public Pet pet = new Pet();", "}"), SAME),
    f"{JAVA}web/Kinds.java": (java("web", I("import example.clinic.owner.Pet.Kind;", PET), "", "public class Kinds {", "  public Kind first = Kind.CAT;", "}"), SAME),
    f"{JAVA}web/Names.java": (java("web", I("import static example.clinic.model.Named.tidy;", NAMED), "", "public class Names {", '  public String first = tidy(" Rex ");', "}"), SAME),
    f"{JAVA}web/Lost.java": (java("web", I("import example.clinic.owner.Stray;", STRAY), "", "public class Lost {", "  public Stray stray;", "}"), java("web", U("import example.clinic.owner.Stray;", DELETED), "", "public class Lost {", "  public Stray stray;", "}")),
    # A use without a statement that names it, in the code and in a test, and a file two steps away.
    f"{JAVA}web/Full.java": (java("web", "public class Full {", B("  public example.clinic.owner.Pet pet;", PET, "full name in the code"), "}"), SAME),
    "src/test/java/example/clinic/owner/PetTests.java": (java("owner", "class PetTests {", B("  Pet pet = new Pet();", PET, "same package"), "}"), SAME),
    f"{JAVA}app/Start.java": (java("app", I("import example.clinic.web.PetPage;", f"{JAVA}web/PetPage.java"), "", "public class Start {", "  public PetPage page = new PetPage();", "}"), SAME),
}


def sides(files):
    """The two trees: path to list of parts."""
    before = {p: b for p, (b, _) in files.items() if b is not GONE}
    after = {p: b if a is SAME else a for p, (b, a) in files.items() if a is not GONE}
    return {"base": before, "head": after}


def text(parts):
    return "\n".join(p if isinstance(p, str) else p.text for p in parts) + "\n"


def truth(files):
    """Each import with its lines, the changed files, and who depends on them over one and over two steps."""
    trees, rows, unknown = sides(files), [], []
    for side, tree in trees.items():
        for path, parts in sorted(tree.items()):
            line = 1
            for part in parts:
                size = 1 if isinstance(part, str) else part.text.count("\n") + 1
                span = {"side": side, "from": path, "first": line, "last": line + size - 1}
                line += size
                if isinstance(part, U): unknown.append({**span, "why": part.why})
                if not isinstance(part, (I, B)): continue
                if part.to not in tree: raise Stop(f"{path} on {side}: {part.to} is not there")
                if isinstance(part, B): rows.append({**span, "to": part.to, "kind": part.what}); continue
                rows.append({**span, "to": part.to, "kind": "import"})
                rows += [{**span, "to": p, "kind": "passage"} for p in part.through]
    changed = sorted(p for p in trees["base"].keys() | trees["head"].keys() if text(trees["base"].get(p, [])) != text(trees["head"].get(p, [])))
    out = {"changed": changed, "imports": rows, "unknown": unknown, "one_step": {}, "two_steps": {}}
    for side in trees:
        leads = lambda to: {r["from"] for r in rows if r["side"] == side and r["kind"] == "import" and r["to"] in to}
        one = leads(set(changed)) - set(changed); two = leads(one) - set(changed) - one
        out["one_step"][side], out["two_steps"][side] = sorted(one), sorted(two)
    return out


def stream(files):
    """The input of git fast-import: main with the files before, pr with one commit more."""
    out = []
    for mark, (branch, side, words, parent) in enumerate((("main", "base", "Before", None), ("pr", "head", "The change", 1)), 1):
        out += [f"commit refs/heads/{branch}", f"mark :{mark}", f"author {WHO}", f"committer {WHO}", f"data {len(words)}", words]
        if parent: out.append(f"from :{parent}")
        out.append("deleteall")
        for path, parts in sorted(sides(files)[side].items()):
            body = text(parts); out += [f"M 100644 inline {path}", f"data {len(body.encode())}", body]
    return "\n".join(out) + "\n"


def make(files, repo):
    repo.mkdir(parents=True); git("init", "-q", "--template=", cwd=repo)
    git("fast-import", "--quiet", cwd=repo, text=stream(files)); git("checkout", "-q", "-f", "pr", cwd=repo)
    facts = truth(files); facts["base"], facts["head"] = (git("rev-parse", b, cwd=repo).strip() for b in ("main", "pr"))
    seen = git("diff", "--name-only", "--no-renames", "main", "pr", cwd=repo).split()
    if sorted(seen) != facts["changed"] or git("status", "--porcelain", cwd=repo): raise Stop(f"{repo}: git sees another change than TRUTH.json")
    return facts


def main(argv=None):
    p = argparse.ArgumentParser(description="Make three small repositories whose imports are known in advance.")
    p.add_argument("folder", help="a folder that does not exist yet")
    out = Path(p.parse_args(argv).folder).resolve()
    if out.exists(): raise Stop(f"{out} exists already, name a new folder")
    out.mkdir()
    doc = {"schema": "h2h.truth/0", "repositories": {name: make(files, out / name) for name, files in (("shop", SHOP), ("wide", WIDE), ("clinic", CLINIC))}}
    (out / "TRUTH.json").write_text(json.dumps(doc, indent=1) + "\n")
    for name, facts in doc["repositories"].items(): print(f"{name}: {facts['base'][:12]}..{facts['head'][:12]}, {len(facts['changed'])} changed paths, {len(facts['imports'])} imports")
    print(out / "TRUTH.json")


if __name__ == "__main__":
    try: main()
    except Stop as why: sys.exit(f"stopped: {why}")
