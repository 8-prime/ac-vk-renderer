#!/usr/bin/env python3
"""Fails if 64-bit Windows programs or DLLs have base relocations of 32 bits (type 3, HIGHLOW).

They should have none. A linker that writes them for the offsets of thread-local variables makes
Windows change these offsets when it loads the file, and the first access to such a variable crashes.
See docs/real-ac.md. usage: check-relocations.py FILE...
"""

import struct
import sys

HIGHLOW = 3


def relocations(data):
    """The type and the address of each, relative to the start of the image."""
    (pe,) = struct.unpack_from("<I", data, 60)
    if data[:2] != b"MZ" or data[pe : pe + 4] != b"PE\0\0":
        raise ValueError("not a Windows program")
    (count,) = struct.unpack_from("<H", data, pe + 6)
    (header_size,) = struct.unpack_from("<H", data, pe + 20)
    header = pe + 24
    if struct.unpack_from("<H", data, header) != (0x20B,):
        raise ValueError("not a 64-bit program")
    table, size = struct.unpack_from("<II", data, header + 112 + 5 * 8)
    if size == 0:
        return
    for i in range(count):
        length, start, stored, offset = struct.unpack_from(
            "<4I", data, header + header_size + 40 * i + 8
        )
        if start <= table < start + max(length, stored):
            at = offset + table - start
            break
    else:
        raise ValueError("the table of relocations is in no section")
    end = at + size
    while at < end:
        page, block = struct.unpack_from("<II", data, at)
        if block < 8:
            raise ValueError("a broken table of relocations")
        for (entry,) in struct.iter_unpack("<H", data[at + 8 : at + block]):
            # Type 0 only fills up a block.
            if entry >> 12:
                yield entry >> 12, page + (entry & 0xFFF)
        at += block


def main():
    if len(sys.argv) < 2:
        sys.exit("usage: check-relocations.py FILE...")
    failed = False
    for path in sys.argv[1:]:
        with open(path, "rb") as file:
            found = list(relocations(file.read()))
        bad = [address for kind, address in found if kind == HIGHLOW]
        print(f"{path}: {len(found)} relocations, {len(bad)} of 32 bits", flush=True)
        if bad:
            print("  at", ", ".join(map(hex, bad[:5])), file=sys.stderr)
            failed = True
    if failed:
        sys.exit("these would crash: the linker is broken, use another version of binutils")


main()
