#!/usr/bin/env python3
"""Merge several Mach-O static libraries into one archive."""
from pathlib import Path
import subprocess
import sys


def read_ar_members(path: Path):
    data = path.read_bytes()
    if not data.startswith(b"!<arch>\n"):
        raise ValueError(f"not an ar archive: {path}")
    pos = 8
    while pos + 60 <= len(data):
        header = data[pos : pos + 60]
        if header[58:60] != b"`\n":
            raise ValueError(f"bad ar header in {path} at {pos}")
        size = int(header[48:58].decode("ascii").strip())
        body = data[pos + 60 : pos + 60 + size]
        name = header[0:16].decode("ascii").rstrip()
        if name.startswith("#1/"):
            name_len = int(name[3:])
            member_name = body[:name_len].rstrip(b"\0").decode("utf-8", "replace")
            payload = body[name_len:]
        else:
            member_name = name.rstrip("/")
            payload = body
        yield member_name, payload
        pos += 60 + size + (size % 2)


def main() -> None:
    ar = sys.argv[1]
    ranlib = sys.argv[2]
    out = Path(sys.argv[3])
    libs = [Path(path) for path in sys.argv[4:]]
    if not libs:
        raise SystemExit("usage: merge-static-libs.py AR RANLIB OUT LIB [LIB ...]")

    work = out.parent / "_merge_objects"
    if work.exists():
        import shutil

        shutil.rmtree(work)
    work.mkdir(parents=True)

    objects = []
    for lib_index, lib in enumerate(libs):
        for obj_index, (member_name, payload) in enumerate(read_ar_members(lib)):
            obj = work / f"{lib_index:02d}_{obj_index:05d}_{Path(member_name).name}"
            obj.write_bytes(payload)
            objects.append(str(obj))

    if out.exists():
        out.unlink()
    subprocess.run([ar, "qc", str(out), *objects], check=True)
    subprocess.run([ranlib, str(out)], check=True)
    print(f"{out}: {len(objects)} objects, {out.stat().st_size} bytes")


if __name__ == "__main__":
    main()
