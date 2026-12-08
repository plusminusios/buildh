#!/usr/bin/env python3
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

MACHO_MAGICS = {
    b"\xcf\xfa\xed\xfe",  # MH_MAGIC_64
    b"\xce\xfa\xed\xfe",  # MH_MAGIC
    b"\xfe\xed\xfa\xcf",  # MH_CIGAM_64
    b"\xfe\xed\xfa\xce",  # MH_CIGAM
    b"\xca\xfe\xba\xbe",  # FAT_MAGIC
}

def main():
    args = sys.argv[1:]
    check_only = "--check-only" in args
    paths = [a for a in args if a != "--check-only"]
    if len(paths) != 1:
        raise SystemExit("Usage: repack-macos-archive.py [--check-only] <archive.a>")

    archive = Path(paths[0])
    with tempfile.TemporaryDirectory(prefix="repack_ar_") as tmp:
        tmp_dir = Path(tmp)
        obj_dir = tmp_dir / "objs"
        obj_dir.mkdir()
        filelist = tmp_dir / "filelist.txt"
        out_path = tmp_dir / "out.a"

        extracted = []
        skipped = []

        with archive.open("rb") as f:
            magic = f.read(8)
            if magic != b"!<arch>\n":
                raise SystemExit(f"Not an ar archive: {magic!r}")

            idx = 0
            while True:
                hdr = f.read(60)
                if not hdr:
                    break
                if len(hdr) < 60:
                    raise SystemExit(f"Truncated ar header ({len(hdr)} bytes)")
                name = hdr[:16]
                size = int(hdr[48:58].strip())
                payload = f.read(size)
                if len(payload) < size:
                    raise SystemExit("Truncated ar member payload")
                if size % 2 == 1:
                    f.read(1)

                stripped = name.strip()
                if stripped in (b"/", b"//", b"/SYM64/") or stripped.startswith(b"__.SYMDEF"):
                    skipped.append(stripped.decode("latin1"))
                    continue

                if name.startswith(b"#1/"):
                    nlen = int(name[3:].strip())
                    payload = payload[nlen:]

                if payload[:4] in MACHO_MAGICS:
                    if not check_only:
                        obj_path = obj_dir / f"{idx:06d}.o"
                        obj_path.write_bytes(payload)
                        extracted.append(str(obj_path))
                    else:
                        extracted.append(f"{idx:06d}.o")
                    idx += 1
                else:
                    skipped.append(f"{stripped.decode('latin1')}({payload[:4].hex()})")

        print(f"Mach-O objects: {len(extracted)}; skipped: {len(skipped)} {skipped[:10]}")
        if not extracted:
            raise SystemExit("No Mach-O object files found inside archive!")

        if check_only:
            return

        filelist.write_text("\n".join(extracted) + "\n")
        subprocess.run(
            [
                "/usr/bin/libtool",
                "-static",
                "-no_warning_for_no_symbols",
                "-filelist",
                str(filelist),
                "-o",
                str(out_path),
            ],
            check=True,
        )
        shutil.move(str(out_path), str(archive))
        print(f"Repacked {archive} ({archive.stat().st_size} bytes)")

if __name__ == "__main__":
    main()
