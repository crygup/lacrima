"""Index a single-VPK DEFLATE ZIP for Lacrima. Only offsets, hashes and VPK metadata are saved."""

import argparse
import bisect
import ctypes as ct
import ctypes.util
import gzip
import hashlib
import json
import mmap
import os
from pathlib import Path
import shutil
import struct
import tempfile
import zipfile
import zlib

U32 = struct.Struct("<I")
WINDOW = bytes(32768)
# An empty-history restart uses a zero-filled DEFLATE stored block. The indexer
# compares every output byte to the original before accepting a restart point.
STORED_HEADER = b"\x00\x00\x80\xff\x7f"


class Stream(ct.Structure):
    _fields_ = [
        (name, typ)
        for name, typ in [
            ("next_in", ct.c_void_p),
            ("avail_in", ct.c_uint),
            ("total_in", ct.c_ulong),
            ("next_out", ct.c_void_p),
            ("avail_out", ct.c_uint),
            ("total_out", ct.c_ulong),
            ("msg", ct.c_void_p),
            ("state", ct.c_void_p),
            ("zalloc", ct.c_void_p),
            ("zfree", ct.c_void_p),
            ("opaque", ct.c_void_p),
            ("data_type", ct.c_int),
            ("adler", ct.c_ulong),
            ("reserved", ct.c_ulong),
        ]
    ]


def boundaries(raw):
    library = ctypes_library()
    library.zlibVersion.restype = ct.c_char_p
    stream = Stream()
    if library.inflateInit2_(
        ct.byref(stream), -15, library.zlibVersion(), ct.sizeof(stream)
    ):
        raise ValueError("Cannot open the DEFLATE stream")
    stream.next_in = ct.cast(ct.c_char_p(raw), ct.c_void_p).value
    stream.avail_in = len(raw)
    buffer = ct.create_string_buffer(1 << 20)
    positions = [(0, 0)]
    try:
        while True:
            stream.next_out = ct.addressof(buffer)
            stream.avail_out = len(buffer)
            status = library.inflate(ct.byref(stream), 5)  # Z_BLOCK
            if status not in (0, 1):
                raise ValueError(f"DEFLATE block error {status}")
            if stream.data_type & 128 or status == 1:
                offset = stream.total_out
                bit = stream.total_in * 8 - (stream.data_type & 7)
                if offset > positions[-1][0]:
                    positions.append((offset, bit))
            if status == 1:
                return positions
    finally:
        library.inflateEnd(ct.byref(stream))


def ctypes_library():
    for name in (
        os.getenv("ZLIB_DLL"),
        ct.util.find_library("z"),
        "zlib1.dll",
        "C:/Program Files/Git/mingw64/bin/zlib1.dll",
    ):
        if name:
            try:
                return ct.CDLL(name)
            except OSError:
                pass
    raise RuntimeError("Set ZLIB_DLL to the zlib shared library")


def alignment(offset):
    """Empty DEFLATE blocks that put the next block at its original bit alignment."""
    bits = []

    def emit(value, width):
        bits.extend((value >> i) & 1 for i in range(width))

    if offset % 2:
        # Empty dynamic tree: 256 absent literals, one end code and one distance code.
        emit(4, 3)
        emit(0, 5)
        emit(0, 5)
        emit(15, 4)
        for symbol in [
            16,
            17,
            18,
            0,
            8,
            7,
            9,
            6,
            10,
            5,
            11,
            4,
            12,
            3,
            13,
            2,
            14,
            1,
            15,
        ]:
            emit(int(symbol in (1, 18)), 3)
        for repeat in (138, 118):
            emit(1, 1)
            emit(repeat - 11, 7)
        emit(0, 1)
        emit(0, 1)
        emit(0, 1)
    while len(bits) % 8 != offset:
        emit(2, 3)
        emit(0, 7)
    prefix = bytearray((len(bits) + 7) // 8)
    for i, b in enumerate(bits):
        prefix[i // 8] |= b << (i % 8)
    return prefix


def extract(data, offset, skip, n, seed):
    prefix = alignment(offset)
    if offset:
        prefix[-1] |= data[0] & ((255 << offset) & 255)
        data = data[1:]
    decoded = zlib.decompressobj(-15).decompress(
        STORED_HEADER + seed + prefix + data, 32768 + skip + n
    )
    return decoded[32768 + skip :]


def seed_refs(data, offset, skip, actual):
    """Identify history positions needed by this slice. Store references to bytes in the HTTP range."""
    n = len(actual)
    zero = extract(data, offset, skip, n, WINDOW)
    if actual == zero:
        return ""
    if len(zero) != n:
        raise ValueError("Short resource")
    low = extract(data, offset, skip, n, bytes(range(256)) * 128)
    high = extract(
        data, offset, skip, n, b"".join(bytes([i]) * 256 for i in range(128))
    )
    needed = {(high[i] << 8) | low[i]: a for i, a in enumerate(actual) if a != zero[i]}
    first = {}
    for i, b in enumerate(data[:65536]):
        first.setdefault(b, i)
        if len(first) == 256:
            break
    seed = bytearray(WINDOW)
    refs = bytearray()
    for cell, b in sorted(needed.items()):
        if b not in first:
            raise LookupError("Need more compressed input")
        seed[cell] = data[first[b]]
        refs.extend(struct.pack("<HH", cell, first[b]))
    if extract(data, offset, skip, n, seed) != actual:
        raise ValueError("Checkpoint failed verification")
    return refs.hex()


def vpk_entries(data):
    sig, ver, size = struct.unpack_from("<III", data)
    if sig != 0x55AA1234 or ver not in (1, 2):
        raise ValueError("Unsupported VPK")
    base = (28 if ver == 2 else 12) + size
    pos = base - size

    def token():
        nonlocal pos
        end = data.find(b"\0", pos, base)
        if end < 0:
            raise ValueError("Invalid directory")
        s = data[pos:end].decode("utf-8")
        pos = end + 1
        return s

    while ext := token():
        while folder := token():
            while name := token():
                _, preload, shard, start, n, term = struct.unpack_from(
                    "<IHHIIH", data, pos
                )
                pos += 18 + preload
                if (
                    term != 65535
                    or shard != 32767
                    or preload
                    or base + start + n > len(data)
                ):
                    raise ValueError("Expected a single embedded VPK")
                yield f"{folder}/{name}.{ext}", base + start, n


def texture_prefix(data, at, size):
    """Keep the resource header and authored mip levels up to 512 pixels."""
    table = at + 8 + U32.unpack_from(data, at + 8)[0]
    head_size = U32.unpack_from(data, at)[0]
    for i in range(U32.unpack_from(data, at + 12)[0]):
        p = table + 12 * i
        if data[p : p + 4] == b"DATA":
            h = p + 4 + U32.unpack_from(data, p + 4)[0]
            break
    else:
        return size, []
    version, flags = struct.unpack_from("<HH", data, h)
    w, ht, depth, fmt, count = struct.unpack_from("<HHHBB", data, h + 20)
    if (
        version != 1
        or flags & 0x70
        or depth > 1
        or fmt not in (1, 2, 4, 20, 21, 27, 28)
    ):
        return size, []
    level = 0
    while max(w, ht) >> level > 512 and level + 1 < count:
        level += 1
    if not level:
        return size, []
    patches = []

    def patch(pos, value):
        patches.append((pos - at, value.hex()))

    patch(h + 20, struct.pack("<HH", max(1, w >> level), max(1, ht >> level)))
    patch(h + 27, bytes([count - level]))
    extra = h + 32 + U32.unpack_from(data, h + 32)[0]
    lengths = None
    for i in range(U32.unpack_from(data, h + 36)[0]):
        kind, offs, _ = struct.unpack_from("<III", data, extra + 12 * i)
        if kind == 4:
            payload = extra + 12 * i + 4 + offs
            sizes = payload + 4 + U32.unpack_from(data, payload + 4)[0]
            if U32.unpack_from(data, payload + 8)[0] < count:
                raise ValueError("Invalid mip count")
            lengths = struct.unpack_from(f"<{count}I", data, sizes)
            patch(sizes, struct.pack(f"<{count-level}I", *lengths[level:]))
            break
    if lengths is None:
        lengths = []
        for i in range(count):
            a, b = max(1, w >> i), max(1, ht >> i)
            lengths.append(
                a * b * 4
                if fmt in (4, 28)
                else ((a + 3) // 4) * ((b + 3) // 4) * (8 if fmt in (1, 27) else 16)
            )
    end = head_size + sum(lengths[level:])
    if end > size:
        raise ValueError("Invalid mip sizes")
    return end, patches


def make_index(archive, url, output, vpk, allowlist=None):
    with zipfile.ZipFile(archive) as z:
        files = [i for i in z.infolist() if i.filename.lower().endswith(".vpk")]
        if len(files) != 1 or files[0].compress_type != zipfile.ZIP_DEFLATED:
            raise ValueError("Expected one DEFLATE-compressed VPK")
        member = files[0]
        if member.file_size > 1 << 30 or archive.stat().st_size > 1 << 30:
            raise ValueError("Archive exceeds the app's 1 GiB limit")
        with z.open(member) as src, open(vpk, "wb") as dst:
            shutil.copyfileobj(src, dst)
    with archive.open("rb") as f:
        f.seek(member.header_offset + 26)
        name, extra = struct.unpack("<HH", f.read(4))
        data_start = member.header_offset + 30 + name + extra
        f.seek(data_start)
        raw = f.read(member.compress_size)
    edges = boundaries(raw)
    with open(vpk, "rb") as f, mmap.mmap(f.fileno(), 0, access=mmap.ACCESS_READ) as v:
        resources = []
        for path, pos, size in vpk_entries(v):
            ext = path.rsplit(".", 1)[-1]
            if ext not in ("vmdl_c", "vmat_c", "vtex_c", "vnmskel_c", "vnmclip_c"):
                continue
            if (
                ext == "vtex_c"
                and allowlist is not None
                and path.lower() not in allowlist
            ):
                continue
            n, patches = texture_prefix(v, pos, size) if ext == "vtex_c" else (size, [])
            if n:
                resources.append((pos, n, patches, path))
        resources.sort()
        groups = []
        for pos, n, patches, path in resources:
            lo = bisect.bisect_right(edges, (pos, 1 << 60)) - 1
            hi = bisect.bisect_left(edges, (pos + n, 0))
            end = (edges[hi][1] + 7) // 8
            while True:
                floor, bit = edges[lo]
                start = bit // 8
                try:
                    refs = seed_refs(
                        raw[start:end], bit % 8, pos - floor, v[pos : pos + n]
                    )
                    break
                except LookupError:
                    if lo == 0:
                        raise
                    lo -= 1
            groups.append(
                (start, end, bit % 8, pos - floor, n, patches, path, pos, refs)
            )
        # Merge adjacent HTTP requests, preserving separate DEFLATE restart points.
        spans = []
        for start, end, bits, skip, n, patches, path, pos, refs in sorted(groups):
            if not spans or start - spans[-1][1] > 512 * 1024:
                spans.append([start, end, []])
            else:
                spans[-1][1] = max(spans[-1][1], end)
            spans[-1][2].append([start, bits, skip, n, patches, path, pos, end, refs])
        tree = bytearray()
        body_size = 0
        dest = {}
        mapped = {}
        for pos, n, patches, path in resources:
            folder, leaf = path.rsplit("/", 1)
            name, ext = leaf.rsplit(".", 1)
            fixed = bytearray(v[pos : pos + n])
            for at, hex_value in patches:
                value = bytes.fromhex(hex_value)
                fixed[at : at + len(value)] = value
            mapped.setdefault(ext, {}).setdefault(folder, []).append(
                (name, path, n, zlib.crc32(fixed))
            )
        for ext, folders in sorted(mapped.items()):
            tree.extend(ext.encode() + b"\0")
            for folder, entries in sorted(folders.items()):
                tree.extend(folder.encode() + b"\0")
                for name, path, n, crc in sorted(entries):
                    tree.extend(
                        name.encode()
                        + b"\0"
                        + struct.pack("<IHHIIH", crc, 0, 32767, body_size, n, 65535)
                    )
                    dest[path] = body_size
                    body_size += n
                tree.append(0)
            tree.append(0)
        tree.append(0)
        header = struct.pack("<7I", 0x55AA1234, 2, len(tree), body_size, 0, 0, 0) + tree
        ranges = []
        for start, end, slices in spans:
            parts = []
            for p, bits, skip, n, patches, path, pos, e, refs in slices:
                parts.append(
                    [
                        p - start,
                        e - p,
                        bits,
                        skip,
                        n,
                        len(header) + dest[path],
                        patches,
                        refs,
                    ]
                )
            ranges.append(
                dict(
                    start=data_start + start,
                    length=end - start,
                    sha256=hashlib.sha256(raw[start:end]).hexdigest(),
                    parts=parts,
                )
            )
        manifest = dict(
            url=url, size=archive.stat().st_size, header=header.hex(), ranges=ranges
        )
        output.write_bytes(
            gzip.compress(json.dumps(manifest, separators=(",", ":")).encode(), mtime=0)
        )
        print(
            len(resources),
            "resources;",
            len(ranges),
            "ranges;",
            sum(r["length"] for r in ranges),
            "bytes of",
            manifest["size"],
            "; index",
            output.stat().st_size,
            flush=True,
        )


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("zip", type=Path)
    p.add_argument("url")
    p.add_argument("output", type=Path)
    p.add_argument(
        "--textures",
        type=Path,
        help="Optional list of textures used by all preview models",
    )
    a = p.parse_args()
    with tempfile.TemporaryDirectory() as d:
        make_index(
            a.zip,
            a.url,
            a.output,
            Path(d) / "mod.vpk",
            (
                set(a.textures.read_text(encoding="utf-8-sig").splitlines())
                if a.textures
                else None
            ),
        )
