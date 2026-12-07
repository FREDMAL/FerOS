#!/usr/bin/env python3
"""Autenticador WPA2-PSK independente (hashlib/hmac + AES do pacote `cryptography`) que gera os vetores do 4-way handshake
usados em system/drivers/network/athcore/src/wpa_vectors.rs. Nada aqui usa o codigo Rust: e uma segunda implementacao para conferir a primeira."""
import hashlib, hmac, struct, sys
from cryptography.hazmat.primitives.keywrap import aes_key_wrap

SSID, PASS = b"Fer", b"senha-de-teste"
AA = bytes.fromhex("a0b1c2d3e4f5"); SPA = bytes.fromhex("000e8e123456")
ANONCE = bytes(range(0x20, 0x40)); SNONCE = bytes(range(0x80, 0xa0)); GTK = bytes(range(0x40, 0x50))
RSN = bytes.fromhex("30140100000fac040100000fac040100000fac020000")

pmk = hashlib.pbkdf2_hmac("sha1", PASS, SSID, 4096, 32)
def prf(k, a, b, n):
    r, i = b"", 0
    while len(r) < n:
        r += hmac.new(k, a + b"\0" + b + bytes([i]), hashlib.sha1).digest(); i += 1
    return r[:n]
ptk = prf(pmk, b"Pairwise key expansion", min(AA, SPA) + max(AA, SPA) + min(ANONCE, SNONCE) + max(ANONCE, SNONCE), 48)
kck, kek, tk = ptk[:16], ptk[16:32], ptk[32:]

def eapol(ver, info, keylen, replay, nonce, data, kck=None):
    body = struct.pack(">BHH", 2, info, keylen) + struct.pack(">Q", replay) + nonce + bytes(16 + 8 + 8) + bytes(16) + struct.pack(">H", len(data)) + data
    m = bytearray(struct.pack(">BBH", ver, 3, len(body)) + body)
    if kck:
        mic = hmac.new(kck, bytes(m), hashlib.sha1).digest()[:16]
        m[81:97] = mic
    return bytes(m)

msg1 = eapol(2, 0x008A, 16, 1, ANONCE, b"")
msg2 = eapol(2, 0x010A, 0, 1, SNONCE, RSN, kck)
kde = bytes([0xdd, 22, 0x00, 0x0f, 0xac, 0x01, 0x01, 0x00]) + GTK
kd = RSN + kde
if len(kd) % 8: kd += b"\xdd" + bytes(7 - len(kd) % 8)
msg3 = eapol(2, 0x13CA, 16, 2, ANONCE, aes_key_wrap(kek, kd), kck)
msg4 = eapol(2, 0x030A, 0, 2, bytes(32), b"", kck)

out = ["// GERADO por tools/vectors/wpa-vectors.py (autenticador independente em Python); nao editar.", "#![allow(dead_code)]"]
for k, v in [("PMK", pmk), ("ANONCE", ANONCE), ("SNONCE", SNONCE), ("GTK", GTK), ("TK", tk), ("MSG1", msg1), ("MSG2", msg2), ("MSG3", msg3), ("MSG4", msg4)]:
    out.append(f'pub const PY_{k}: &str = "{v.hex()}";')
open(sys.argv[1] if len(sys.argv) > 1 else "wpa_vectors.rs", "w").write("\n".join(out) + "\n")
