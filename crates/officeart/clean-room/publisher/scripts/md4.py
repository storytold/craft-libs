"""MD4 message digest per RFC 1320 (stdlib-only; hashlib's md4 is unavailable here)."""
import struct


def md4(data):
    def lrot(x, n):
        x &= 0xFFFFFFFF
        return ((x << n) | (x >> (32 - n))) & 0xFFFFFFFF
    msg = bytearray(data)
    ml = (8 * len(data)) & 0xFFFFFFFFFFFFFFFF
    msg.append(0x80)
    while len(msg) % 64 != 56:
        msg.append(0)
    msg += struct.pack("<Q", ml)
    a, b, c, d = 0x67452301, 0xEFCDAB89, 0x98BADCFE, 0x10325476
    for i in range(0, len(msg), 64):
        x = struct.unpack("<16I", msg[i:i + 64])
        aa, bb, cc, dd = a, b, c, d
        f = lambda x_, y, z: (x_ & y) | (~x_ & z)  # noqa: E731
        g = lambda x_, y, z: (x_ & y) | (x_ & z) | (y & z)  # noqa: E731
        h = lambda x_, y, z: x_ ^ y ^ z  # noqa: E731
        for k in range(16):
            s = (3, 7, 11, 19)[k % 4]
            if k % 4 == 0:
                a = lrot(a + f(b, c, d) + x[k], s)
            elif k % 4 == 1:
                d = lrot(d + f(a, b, c) + x[k], s)
            elif k % 4 == 2:
                c = lrot(c + f(d, a, b) + x[k], s)
            else:
                b = lrot(b + f(c, d, a) + x[k], s)
        for k in range(16):
            idx = (k % 4) * 4 + k // 4
            s = (3, 5, 9, 13)[k % 4]
            t = x[idx] + 0x5A827999
            if k % 4 == 0:
                a = lrot(a + g(b, c, d) + t, s)
            elif k % 4 == 1:
                d = lrot(d + g(a, b, c) + t, s)
            elif k % 4 == 2:
                c = lrot(c + g(d, a, b) + t, s)
            else:
                b = lrot(b + g(c, d, a) + t, s)
        order = (0, 8, 4, 12, 2, 10, 6, 14, 1, 9, 5, 13, 3, 11, 7, 15)
        for k in range(16):
            s = (3, 9, 11, 15)[k % 4]
            t = x[order[k]] + 0x6ED9EBA1
            if k % 4 == 0:
                a = lrot(a + h(b, c, d) + t, s)
            elif k % 4 == 1:
                d = lrot(d + h(a, b, c) + t, s)
            elif k % 4 == 2:
                c = lrot(c + h(d, a, b) + t, s)
            else:
                b = lrot(b + h(c, d, a) + t, s)
        a, b, c, d = [(v + w) & 0xFFFFFFFF for v, w in zip((a, b, c, d), (aa, bb, cc, dd))]
    return struct.pack("<4I", a, b, c, d).hex()


if __name__ == "__main__":
    # RFC 1320 test vectors
    assert md4(b"") == "31d6cfe0d16ae931b73c59d7e0c089c0"
    assert md4(b"abc") == "a448017aaf21d8525fc10ae87aa6729d"
    assert md4(b"message digest") == "d9130a8164549fe818874806e1c7014b"
    print("md4 ok")
