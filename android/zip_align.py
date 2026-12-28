#!/usr/bin/env python3
"""APK packing with 16 KB aligned native libraries (zipalign 34.0.0 has no -P option).

zip_align.py pack <base.apk> <folder> <out.apk>
zip_align.py check <apk>
"""
import pathlib
import struct
import sys
import zipfile

PAGE = 16384


def alignment(name):
    return PAGE if name.endswith(".so") else 4


def pack(base, folder, out):
    root = pathlib.Path(folder)
    with zipfile.ZipFile(base) as source, zipfile.ZipFile(out, "w") as target:
        entries = [(i.filename, source.read(i), i.compress_type) for i in source.infolist()]
        for f in sorted(p for p in root.rglob("*") if p.is_file()):
            kind = zipfile.ZIP_STORED if f.suffix == ".so" else zipfile.ZIP_DEFLATED
            entries.append((f.relative_to(root).as_posix(), f.read_bytes(), kind))
        for name, data, kind in entries:
            info = zipfile.ZipInfo(name, (1981, 1, 1, 0, 0, 0))
            info.compress_type = kind
            if kind == zipfile.ZIP_STORED:
                # Pad the local header's extra field (Android's 0xD935 alignment record).
                align = alignment(name)
                start = target.fp.tell() + 30 + len(name.encode()) + 6
                padding = -start % align
                info.extra = struct.pack("<HHH", 0xD935, 2 + padding, align) + bytes(padding)
            target.writestr(info, data)


def check(apk):
    bad = []
    with zipfile.ZipFile(apk) as z, open(apk, "rb") as raw:
        for i in z.infolist():
            if i.compress_type != zipfile.ZIP_STORED:
                continue
            raw.seek(i.header_offset + 26)
            name_length, extra_length = struct.unpack("<HH", raw.read(4))
            if (i.header_offset + 30 + name_length + extra_length) % alignment(i.filename):
                bad.append(i.filename)
    if bad:
        sys.exit("misaligned entries: " + ", ".join(bad))


if __name__ == "__main__":
    {"pack": pack, "check": check}[sys.argv[1]](*sys.argv[2:])
