"""Test the first map using a local installer and a native release archive."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import time
import zlib

TAG = "v1.0.0-preview.1"
URL = f"https://github.com/RaunakGengiti2725/veryn./releases/download/{TAG}"
TARGETS = {
    ("Darwin", "arm64"): "aarch64-apple-darwin",
    ("Darwin", "x86_64"): "x86_64-apple-darwin",
    ("Linux", "aarch64"): "aarch64-unknown-linux-gnu",
    ("Linux", "x86_64"): "x86_64-unknown-linux-gnu",
}
INSTALL = 'curl -fsSL "$RELEASE/install.sh" | sh'
MAP = ".git/veryn/map.html"
WARN = "permission checks were not checked, there is no policy"


def require(ok, detail):
    if not ok:
        raise RuntimeError(detail)


def sha(path):
    digest = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def script(path, body):
    path.write_text("#!/bin/sh\nset -eu\n" + body)
    path.chmod(0o700)


# Only the two exact release requests have local responses. Record all attempts,
# including requests the installer or program might ignore on failure.
CURL = r'''
printf 'curl %s\n' "$*" >> "$TRACE"
if [ "$#" = 2 ] && [ "$1" = -fsSL ] && [ "$2" = "$RELEASE/install.sh" ]; then
    exec cat "$ASSETS/install.sh"
fi
[ "$#" = 11 ] || exit 90
[ "$1 $2 $3 $4" = '--disable --fail --silent --location' ] || exit 91
[ "$5 $6 $7 $8 $9" = '--proto =https --proto-redir =https --output' ] || exit 92
[ "${11}" = "$RELEASE/$ARCHIVE" ] || exit 93
cat "$ASSETS/$ARCHIVE" > "${10}"
printf 'served archive\n' >> "$TRACE"
'''


def fixture(repo, env):
    # Create a one-file local history directly, without Git identity, hooks,
    # a remote, a checkout, or any write to the surrounding repository.
    dot = repo / ".git"
    (dot / "refs/heads").mkdir(parents=True)
    (dot / "HEAD").write_text("ref: refs/heads/main\n")

    def obj(kind, data):
        raw = f"{kind} {len(data)}\0".encode() + data
        oid = hashlib.sha1(raw).hexdigest()
        dest = dot / "objects" / oid[:2] / oid[2:]
        dest.parent.mkdir(parents=True, exist_ok=True)
        dest.write_bytes(zlib.compress(raw))
        return oid

    blob = obj("blob", b"export const count = 1;\n")
    tree = obj("tree", b"100644 tally.ts\0" + bytes.fromhex(blob))
    who = "Fixture <fixture@example.invalid> 1700000000 +0000"
    head = obj("commit", f"tree {tree}\nauthor {who}\ncommitter {who}\n\nfixture\n".encode())
    (dot / "refs/heads/main").write_text(head + "\n")
    (repo / "tally.ts").write_text("export const count = 2;\n")
    subprocess.run(["git", "read-tree", "HEAD"], cwd=repo, env=env, check=True)
    status = subprocess.check_output(["git", "status", "--porcelain"], cwd=repo, env=env)
    require(status == b" M tally.ts\n", "expected one unstaged edit")


def prepare(folder, case, args):
    repo, home, tools, assets, tmp = [folder / d for d in ("my repo", "home", "bin", "assets", "tmp")]
    for d in (repo, home, tools, assets, tmp):
        d.mkdir(parents=True)
    # The only curl on PATH is local. No Rust tools, launchers, credential
    # helpers, preinstalled veryn, or user shell startup files are inherited.
    names = ("sh git uname getconf mktemp mkdir dirname basename cat cp mv ln "
             "chmod shasum sha256sum cut awk sed grep tr head wc ls readlink "
             "gzip gunzip xz zcat cmp sort printf env id date touch install rm rmdir")
    for name in names.split():
        path = shutil.which(name, path="/usr/bin:/bin")
        if path and not (name == "uname" and case == "unknown"):
            (tools / name).symlink_to(path)
    if case == "unknown":
        script(tools / "uname", "echo UnsupportedOS\n")
    script(tools / "curl", CURL)
    script(tools / "tar", """echo unpack >> "$TRACE"
exec /usr/bin/tar "$@"
""")
    archive = assets / args.archive.name
    shutil.copyfile(args.installer, assets / "install.sh")
    shutil.copyfile(args.archive, archive)
    if case == "digest":
        # Change only the gzip timestamp. A broken verifier would still see
        # a valid, extractable archive containing the same native program.
        with archive.open("r+b") as stream:
            require(stream.read(2) == b"\x1f\x8b", "expected gzip")
            stream.seek(4)
            byte = stream.read(1)[0]
            stream.seek(4)
            stream.write(bytes([byte ^ 1]))
    require(sha(assets / "install.sh") == args.installer_sha, "installer changed")
    served = sha(archive)
    require((served != args.archive_sha) == (case == "digest"), "unexpected archive digest")
    (folder / "served.sha256").write_text(served + "\n")
    env = dict(HOME=str(home), PATH=str(tools), TMPDIR=str(tmp), LC_ALL="C",
               GIT_CONFIG_NOSYSTEM="1", GIT_CONFIG_GLOBAL="/dev/null",
               GIT_ALLOW_PROTOCOL="", GIT_NO_LAZY_FETCH="1", GIT_TERMINAL_PROMPT="0",
               TRACE=str(folder / "trace"), RELEASE=URL, ARCHIVE=archive.name,
               ASSETS=str(assets))
    fixture(repo, env)
    require(not any(home.iterdir()), "HOME was populated during setup")
    require(not shutil.which("veryn", path=env["PATH"]), "veryn already available")
    return repo, env


def run(folder, case, args):
    repo, env = prepare(folder, case, args)
    direct = ".git/veryn/bin/veryn"
    program = repo / direct
    command = INSTALL
    if case == "chosen":
        chosen = folder / "chosen bin"
        chosen.mkdir()
        env["DEST"] = str(chosen)
        env["PATH"] = str(chosen) + os.pathsep + env["PATH"]
        command += ' -s -- "$DEST"'
        program = chosen / "veryn"
    page = repo / MAP
    trace = folder / "trace"

    def timed(step, cmd):
        start = time.monotonic_ns()
        try:
            p = subprocess.run(cmd, cwd=repo, env=env, capture_output=True, timeout=60)
        except subprocess.TimeoutExpired as error:
            (folder / (step + ".stdout")).write_bytes(error.stdout or b"")
            (folder / (step + ".stderr")).write_bytes(error.stderr or b"")
            (folder / (step + ".exit")).write_text("timeout\n")
            raise
        end = time.monotonic_ns()
        (folder / (step + ".stdout")).write_bytes(p.stdout)
        (folder / (step + ".stderr")).write_bytes(p.stderr)
        (folder / (step + ".exit")).write_text(str(p.returncode) + "\n")
        return p, start, end

    install, t0, t1 = timed("install", ["sh", "-c", command])
    events = trace.read_text().splitlines()
    require(events and events[0] == "curl -fsSL " + URL + "/install.sh", events)
    require(not os.path.lexists(page), "map appeared before first run")
    require(not any(Path(env["HOME"]).iterdir()), "installer changed HOME")
    if case == "unknown":
        require(len(events) == 1, events)
    else:
        require(len(events) >= 3 and events[1].startswith("curl ")
                and events[2] == "served archive", events)
    if case in ("unknown", "digest"):
        reason = {"digest": "archive checksum mismatch", "unknown": "no binary for this platform"}
        require(install.returncode > 0, "installer did not refuse " + case)
        require(not install.stdout and install.stderr == f"veryn: {reason[case]}\n".encode(),
                "expected a single specific diagnostic for " + case)
        require(len(events) == (3 if case == "digest" else 1), events)
        require(not any(p.is_file() or p.is_symlink() for p in folder.rglob("veryn")),
                "refused input left a program")
        require(not os.path.lexists(program), "refused input was installed")
        return {"refused": case, "exit": install.returncode, "install_ns": t1 - t0}

    require(install.returncode == 0 and not install.stderr and events[3:] == ["unpack"], events)
    require(program.is_file() and program.resolve() == program and os.access(program, os.X_OK),
            "missing or indirect executable")
    require(sha(program) == args.binary_sha, "installed program is not the reviewed build")
    path_line = f"export PATH='{program.parent}':\"$PATH\""
    instructions = install.stdout.decode().splitlines()
    resolved = shutil.which("veryn", path=env["PATH"])
    if case == "chosen":
        require(instructions == ["veryn"] and resolved == str(program), "wrong chosen folder")
        require(not os.path.lexists(repo / direct), "unexpected second installation")
    else:
        require(instructions == [direct, path_line], "unexpected run or PATH instructions")
        require(resolved is None, "installer changed original command resolution")
    # Never evaluate arbitrary program output. The printed lines must exactly
    # match the literal commands derived above from our own fixture path.
    invocation = {"direct": direct, "original": "veryn",
                  "session": path_line + "\nveryn", "chosen": "veryn"}[case]
    cli, t2, t3 = timed("veryn", ["sh", "-c", invocation])
    row = {"command": invocation, "exit": cli.returncode, "install_ns": t1 - t0,
           "veryn_ns": t3 - t2, "resolved_before_command": resolved}
    require(trace.read_text().splitlines() == events, "unexpected fetch or unpack on first run")
    require(not any(Path(env["HOME"]).iterdir()), "unexpected HOME change")
    if case == "original":
        require(cli.returncode == 127 and not cli.stdout and b"veryn" in cli.stderr
                and b"not found" in cli.stderr and not os.path.lexists(page),
                "expected a fresh shell to report veryn not found without a map")
        return dict(row, outcome="command not found", map_read_ns=None)
    start = time.monotonic_ns()
    require(page.is_file() and page.resolve() == page, "missing or indirect map")
    data = page.read_bytes()
    end = time.monotonic_ns()
    receipt = cli.stdout.decode().splitlines()
    # Neither side has a policy. There is no policy comparison issue.
    require(cli.returncode == 4 and not cli.stderr and 1 <= len(receipt) <= 5, "unexpected receipt")
    require(any(WARN in line for line in receipt) and any(MAP in line for line in receipt),
            "missing policy warning or map path")
    html = data.decode().strip()
    require(html.lower().startswith("<!doctype html>") and html.endswith("</html>")
            and "tally.ts" in html and '<button class="node"' in html,
            "missing changed file or graph in map")
    row.update(outcome="incomplete check", map_read_ns=end - start,
               map_bytes=len(data), map_sha256=hashlib.sha256(data).hexdigest())
    if case == "direct":
        row["install_start_to_map_read_ns"] = end - t0
    return row


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("installer", type=Path)
    parser.add_argument("archive", type=Path)
    for name in ("installer", "archive", "binary"):
        parser.add_argument("--" + name + "-sha", required=True)
    parser.add_argument("--machine", required=True, help="Runner label")
    parser.add_argument("--root", type=Path, required=True,
                        help="Existing absolute scratch directory without symlinks")
    args = parser.parse_args()
    host = (platform.system(), platform.machine())
    target = TARGETS.get(host)
    require(target, f"no native release for {host}")
    require(args.archive.name == f"veryn-{TAG}-{target}.tar.gz", "wrong archive name")
    require(sha(args.installer) == args.installer_sha, "wrong installer")
    require(sha(args.archive) == args.archive_sha, "wrong archive")
    pin = f"{target}) archive_sha='{args.archive_sha}' binary_sha='{args.binary_sha}'"
    require(pin in args.installer.read_text(), "wrong native release pins")
    require(args.root.is_dir() and args.root.resolve() == args.root,
            "scratch root must exist and be direct")
    os.umask(0o077)
    output = Path(tempfile.mkdtemp(prefix="first-map-", dir=args.root))
    print(output, flush=True)
    report = {
        "machine": args.machine, "target": target, "system": platform.platform(),
        "utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
        "transport": "local file stand-in for curl", "tag": TAG,
        "script_sha256": sha(Path(__file__)), "installer_sha256": args.installer_sha,
        "archive_sha256": args.archive_sha, "binary_sha256": args.binary_sha,
    }
    cases = ("direct", "original", "session", "chosen", "digest", "unknown")
    report["cases"] = {name: "not run" for name in cases}
    for case in cases:
        try:
            report["cases"][case] = run(output / case, case, args)
        except Exception as error:
            # Runners discard the case directory. Include the completed steps
            # in the log even when a later assertion or command fails.
            failure = {"failure": str(error)}
            for status in sorted((output / case).glob("*.exit")):
                failure[status.stem] = {
                    "exit": status.read_text().strip(),
                    "stdout": status.with_suffix(".stdout").read_text(errors="replace"),
                    "stderr": status.with_suffix(".stderr").read_text(errors="replace"),
                }
            report["cases"][case] = failure
            print(json.dumps(report, indent=2), flush=True)
            raise
        finally:
            (output / "result.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report, indent=2))


if __name__ == "__main__":
    main()
