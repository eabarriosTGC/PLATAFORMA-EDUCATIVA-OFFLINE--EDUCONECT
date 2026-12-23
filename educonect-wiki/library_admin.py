"""Local operator utility. Stop Wiki before modifying its library."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import shutil
import stat
import tempfile

BLOCK = 1024 * 1024
RESERVE = 64 * BLOCK
MAGIC = b"ZIM\x04"


def storage(root):
    usage = shutil.disk_usage(root)
    return {"total_bytes": usage.total, "free_bytes": usage.free,
            "used_bytes": usage.used}


def import_zim(root, source, expected):
    if not re.fullmatch(r"[0-9a-fA-F]{64}", expected):
        raise ValueError("expected SHA-256 must contain 64 hex digits")
    if source.suffix != ".zim" or not stat.S_ISREG(source.lstat().st_mode):
        raise ValueError("source must be a regular .zim file")
    if not re.fullmatch(r"[A-Za-z0-9][A-Za-z0-9_.-]*\.zim", source.name):
        raise ValueError("unsupported library filename")
    target = root / source.name
    if os.path.lexists(target):
        raise FileExistsError(target)
    temp = None
    try:
        with source.open("rb") as src:
            size = os.fstat(src.fileno()).st_size
            if src.read(4) != MAGIC:
                raise ValueError("invalid ZIM magic")
            src.seek(0)
            if storage(root)["free_bytes"] < size + RESERVE:
                raise OSError("insufficient free space including reserve")
            digest = hashlib.sha256()
            copied = 0
            with tempfile.NamedTemporaryFile(dir=root, prefix=".import-", suffix=".part",
                                             delete=False) as dst:
                temp = Path(dst.name)
                while chunk := src.read(BLOCK):
                    copied += len(chunk)
                    if copied > size:
                        raise ValueError("source grew during import")
                    dst.write(chunk)
                    digest.update(chunk)
                dst.flush()
                os.fsync(dst.fileno())
            if copied != size or digest.hexdigest() != expected.lower():
                raise ValueError("size or SHA-256 mismatch")
        # Same filesystem, atomic no-clobber publication. Fail closed if unsupported.
        os.link(temp, target)
        return {"name": target.name, "bytes": copied, "sha256": digest.hexdigest()}
    finally:
        if temp is not None:
            temp.unlink(missing_ok=True)


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--root", required=True, type=Path)
    sub = p.add_subparsers(dest="command", required=True)
    sub.add_parser("storage")
    imp = sub.add_parser("import")
    imp.add_argument("source", type=Path)
    imp.add_argument("--sha256", required=True)
    imp.add_argument("--service-stopped", action="store_true", required=True)
    a = p.parse_args()
    try:
        root = a.root.resolve(strict=True)
        if not root.is_dir():
            raise ValueError("root must be a directory")
        result = storage(root) if a.command == "storage" else import_zim(root, a.source, a.sha256)
        print(json.dumps(result, indent=2))
    except (OSError, ValueError) as exc:
        p.exit(1, f"Error: {exc}\n")


if __name__ == "__main__":
    main()
