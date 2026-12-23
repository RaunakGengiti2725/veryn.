"""Links the packages of a workspace into node_modules, as an install without network would.

usage: link.py <copy of a repository>     prints one line for each link
Reads only the manifests: `workspaces` of package.json and `packages` of pnpm-workspace.yaml.
"""
import json, os, pathlib, re, subprocess, sys

root = pathlib.Path(sys.argv[1]).resolve()
names = pathlib.Path(str(root) + ".files")
listed = names.read_bytes().replace(b"\n", b"\0") if names.exists() else subprocess.run(["git", "-C", root, "ls-files", "-z"], check=True, capture_output=True).stdout
manifests = [p for p in map(os.fsdecode, listed.split(b"\0")) if p.rsplit("/", 1)[-1] == "package.json" and "/" in p]


def patterns(folder):
    """The globs of one workspace root, in order. A leading ! takes folders out again."""
    found = []
    try:
        value = json.loads((folder / "package.json").read_text()).get("workspaces") or []
        found += value if isinstance(value, list) else value.get("packages", [])
    except (OSError, ValueError):
        pass
    try:
        text = (folder / "pnpm-workspace.yaml").read_text()
        block = re.search(r"^packages:[ \t]*\n((?:[ \t]*(?:-.*|#.*)?\n)+)", text, re.M)
        found += [m.strip("'\" ") for m in re.findall(r"^[ \t]*-[ \t]*(.+?)[ \t]*$", block[1], re.M)] if block else []
    except OSError:
        pass
    return found


count = 0
for top in sorted({root, *(root / os.path.dirname(m) for m in manifests)}):
    globs = patterns(top)
    for manifest in manifests if globs else []:
        folder = root / os.path.dirname(manifest)
        if not folder.is_relative_to(top) or folder == top:
            continue
        inside, member = pathlib.PurePosixPath(folder.relative_to(top).as_posix()), False
        for glob in globs:
            out, glob = glob.startswith("!"), glob.lstrip("!").removeprefix("./").rstrip("/")
            if inside.full_match(glob):
                member = not out
        try:
            name = json.loads((root / manifest).read_text()).get("name")
        except ValueError:
            continue
        if member and isinstance(name, str) and re.fullmatch(r"(@[\w.~-]+/)?[\w.~-]+", name):
            link = top / "node_modules" / name
            link.parent.mkdir(parents=True, exist_ok=True)
            if not link.is_symlink():
                link.symlink_to(folder)
                count += 1
                print(f"{link.relative_to(root)} -> {folder.relative_to(root)}")
(root / "node_modules").mkdir(exist_ok=True)
print(f"{count} packages linked", file=sys.stderr)
