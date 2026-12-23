"""A certificate for 127.0.0.1 made with the standard library alone: a new P-256 key at each call, good for
one test and nothing else."""
import hashlib
import secrets
import ssl

_P = 2 ** 256 - 2 ** 224 + 2 ** 192 + 2 ** 96 - 1
_N = 0xffffffff00000000ffffffffffffffffbce6faada7179e84f3b9cac2fc632551
_G = (0x6b17d1f2e12c4247f8bce6e563a440f277037d812deb33a0f4a13945d898c296,
      0x4fe342e2fe1a7f9b8ee7eb4a7c0f9e162bce33576b315ececbb6406837bf51f5)


def _add(a, b):
    if a is None or b is None:
        return a or b
    if a[0] == b[0] and (a[1] + b[1]) % _P == 0:
        return None
    if a == b:
        m = (3 * a[0] ** 2 - 3) * pow(2 * a[1], -1, _P)
    else:
        m = (b[1] - a[1]) * pow(b[0] - a[0], -1, _P)
    x = (m * m - a[0] - b[0]) % _P
    return x, (m * (a[0] - x) - a[1]) % _P


def _mul(k):
    out, step = None, _G
    while k:
        if k & 1:
            out = _add(out, step)
        step, k = _add(step, step), k >> 1
    return out


def _der(tag, *parts):
    b = b"".join(parts)
    n = len(b)
    size = bytes([n]) if n < 128 else b"\x82" + n.to_bytes(2, "big") if n > 255 else bytes([0x81, n])
    return bytes([tag]) + size + b


def _int(n):
    return _der(2, n.to_bytes(n.bit_length() // 8 + 1, "big"))


def make(folder):
    """Writes cert.pem and key.pem into folder (a pathlib path) and returns the two paths as text."""
    k = secrets.randbelow(_N - 1) + 1
    p256 = _der(6, bytes.fromhex("2a8648ce3d030107"))
    pub = _der(0x30, _der(0x30, _der(6, bytes.fromhex("2a8648ce3d0201")), p256),
               _der(3, b"\0\x04", *(v.to_bytes(32, "big") for v in _mul(k))))
    alg = _der(0x30, _der(6, bytes.fromhex("2a8648ce3d040302")))                    # ECDSA with SHA-256
    name = _der(0x30, _der(0x31, _der(0x30, _der(6, b"\x55\x04\x03"), _der(12, b"goose test"))))
    dates = _der(0x30, _der(23, b"200101000000Z"), _der(23, b"491231235959Z"))
    alt = _der(0x30, _der(6, b"\x55\x1d\x11"), _der(4, _der(0x30, _der(0x87, bytes([127, 0, 0, 1])))))
    body = _der(0x30, _der(0xa0, _int(2)), _int(1), alg, name, dates, name, pub, _der(0xa3, _der(0x30, alt)))
    e, once = int.from_bytes(hashlib.sha256(body).digest(), "big"), secrets.randbelow(_N - 1) + 1
    r = _mul(once)[0] % _N
    sig = _der(0x30, _int(r), _int(pow(once, -1, _N) * (e + r * k) % _N))
    cert = ssl.DER_cert_to_PEM_cert(_der(0x30, body, alg, _der(3, b"\0", sig)))
    key = ssl.DER_cert_to_PEM_cert(_der(0x30, _int(1), _der(4, k.to_bytes(32, "big")), _der(0xa0, p256)))
    (folder / "cert.pem").write_text(cert)
    (folder / "key.pem").write_text(key.replace("CERTIFICATE", "EC PRIVATE" + " KEY"))
    return str(folder / "cert.pem"), str(folder / "key.pem")
