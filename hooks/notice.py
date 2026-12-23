"""Report whether the last check in this session produced the same result."""
import hashlib
import json
import os
from pathlib import Path
import sys
import tempfile


def open_marker(path, flags):
    return os.open(path, flags | os.O_NOFOLLOW | os.O_NONBLOCK)


def repeated(directory, status):
    report, separator, event = sys.stdin.buffer.read().partition(b"\0")
    if not separator:
        return False
    session = json.loads(event).get("session_id")
    if not isinstance(session, str) or not session:
        return False
    marker = directory / ("notice-" + hashlib.sha256(session.encode()).hexdigest())
    fingerprint = hashlib.sha256(status.encode() + separator + report).hexdigest()
    if marker.is_symlink():
        return False
    same = False
    if marker.exists():
        if not marker.is_file() or marker.stat().st_mode & 0o600 != 0o600:
            return False
        with open(marker, "rb", opener=open_marker) as previous:
            same = previous.read(65) == fingerprint.encode()
    with tempfile.NamedTemporaryFile(dir=directory, mode="w", delete=False) as f:
        f.write(fingerprint)
    os.replace(f.name, marker)
    return same


if __name__ == "__main__":
    if repeated(Path(sys.argv[1]), sys.argv[2]):
        print("repeat")
