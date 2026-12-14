"""Static evidence only. Never boot or modify this sysupgrade image."""
import hashlib
import lzma
import struct
import tarfile

from guest import require, sha

RELEASE = "e2d6dc818809a4b5bfc81a1c49df37342e41401c999c4f035d9729592d73ba38"
FIT = "abc43bdc4368f888277164ef39e6214cea9080998473bd8c6ed9bd507c39dafb"
KERNEL = "a283797697b02dde89c70260c1d0ac350edd1e6360e1c04e2b743a4228f5f0ba"
FDT = "5ebbe0671eabe9b16f08573a6bc26192d7552e7447aadbc4c8a090c5b2ee1f3f"


def properties(data):
    """Only invoked after hashing the exact pinned FIT/DTB input."""
    magic, size, pos, names = struct.unpack_from(">4I", data)
    require(magic == 0xd00dfeed and size <= len(data), "wrong flattened tree")
    stack = []
    while True:
        tag, = struct.unpack_from(">I", data, pos)
        pos += 4
        if tag == 1:  # FDT_BEGIN_NODE
            stop = data.index(b"\0", pos)
            stack.append(data[pos:stop].decode())
            pos = (stop + 4) & ~3
        elif tag == 2:
            stack.pop()
        elif tag == 3:  # FDT_PROP
            n, offset = struct.unpack_from(">II", data, pos)
            pos += 8
            start = names + offset
            name = data[start:data.index(b"\0", start)].decode()
            yield "/".join(stack), name, data[pos:pos+n]
            pos = (pos + n + 3) & ~3
        elif tag == 9:
            return
        elif tag != 4:
            raise ValueError("unexpected FDT tag")


def verify(release, image):
    require(sha(release) == RELEASE, "expected released v0.4.1 sysupgrade")
    folder = "sysupgrade-xiaomi_mi-router-ax3000t/"
    with tarfile.open(release) as archive:
        fit = archive.extractfile(folder + "kernel").read()
        root = archive.extractfile(folder + "root").read()
    require(sha(image) == hashlib.sha256(root).hexdigest(), "inconsistent release roots")
    require(hashlib.sha256(fit).hexdigest() == FIT, "unexpected FIT")
    blobs = [(n, v) for n, k, v in properties(fit) if k == "data"]
    compressed, = [v for n, v in blobs if n.startswith("/images/kernel")]
    dtb, = [v for n, v in blobs if n.startswith("/images/fdt")]
    kernel = lzma.LZMADecompressor().decompress(compressed, max_length=64 << 20)
    require(hashlib.sha256(kernel).hexdigest() == KERNEL, "unexpected kernel")
    require(hashlib.sha256(dtb).hexdigest() == FDT, "unexpected board")
    trng = {k: v.rstrip(b"\0").decode() for n, k, v in properties(dtb)
            if n == "/trng" and k in ("compatible", "status")}
    require(trng == {"compatible": "mediatek,mt7981-rng"}, "wrong board path")
    symbols = ["hwrng", "rng_current", "smccc_trng", "jitterentropy",
               "random: crng init done", "mediatek,mt7981-rng", "IKCFG_ST"]
    return {"fit_sha256": FIT, "kernel_sha256": KERNEL, "dtb_sha256": FDT,
            "kernel_bytes": len(fit), "root_bytes": len(root), "sysupgrade_bytes": release.stat().st_size,
            "trng": trng, "kernel_string_offsets": {s: kernel.find(s.encode()) for s in symbols}}
