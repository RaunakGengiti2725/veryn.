"""Render the installer from the four archives in the release job."""
import hashlib
from pathlib import Path
import sys
import tarfile

TARGETS = (
    "aarch64-apple-darwin",
    "x86_64-apple-darwin",
    "aarch64-unknown-linux-gnu",
    "x86_64-unknown-linux-gnu",
)


def render(tag, dist):
    script = (Path(__file__).resolve().parents[1] / "install.sh").read_text()
    if script.count(f"\ntag={tag}\n") != 1:
        raise ValueError("the installer and release tags differ")
    for target in TARGETS:
        archive = dist / f"veryn-{target}" / f"veryn-{tag}-{target}.tar.gz"
        digest = hashlib.sha256(archive.read_bytes()).hexdigest()
        checksum = archive.with_name(archive.name + ".sha256")
        if checksum.read_bytes() != f"{digest}  {archive.name}\n".encode():
            raise ValueError(f"wrong archive or checksum for {target}")
        with tarfile.open(archive, "r:gz") as package:
            entries = [m for m in package if m.name == "veryn"]
            if len(entries) != 1 or not entries[0].isfile() or not entries[0].size:
                raise ValueError(f"expected one regular executable for {target}")
            binary = hashlib.sha256(package.extractfile(entries[0]).read()).hexdigest()
        slot = f"{target}) archive_sha='' binary_sha='' ;;"
        if script.count(slot) != 1:
            raise ValueError(f"expected one empty slot for {target}")
        script = script.replace(slot, f"{target}) archive_sha='{digest}' binary_sha='{binary}' ;;")
    return script


if __name__ == "__main__":
    sys.stdout.write(render(sys.argv[1], Path(sys.argv[2])))
