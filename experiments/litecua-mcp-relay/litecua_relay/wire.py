"""Only the addressed viewer can read arguments or produce a matching reply."""
import base64
import json
import os
from pathlib import Path

from cryptography.hazmat.primitives import hashes
from cryptography.hazmat.primitives.asymmetric.x25519 import X25519PrivateKey, X25519PublicKey
from cryptography.hazmat.primitives.ciphers.aead import AESGCM
from cryptography.hazmat.primitives.kdf.hkdf import HKDF

PLUGIN = "litecua_relay"
METHOD = "mcp.call"
MAX_LINE = 4 * 1024 * 1024
MAX_ARG = 128 * 1024
PREFIX = "lcua1-"


def catalog():
    return json.loads(Path(__file__).with_name("tools.json").read_bytes())["tools"]


def label(key: X25519PrivateKey):
    raw = key.public_key().public_bytes_raw()
    return PREFIX + base64.b32encode(raw).decode().rstrip("=").lower()


def encode(value):
    return json.dumps(value, separators=(",", ":"), allow_nan=False, ensure_ascii=False).encode()


def channel(key, peer, session, target):
    if not peer.startswith(PREFIX) or len(peer) != len(PREFIX) + 52:
        raise ValueError("invalid peer")
    raw = base64.b32decode(peer[len(PREFIX):].upper() + "====")
    shared = key.exchange(X25519PublicKey.from_public_bytes(raw))
    # Bind both exact encodings, including the sender used as the replay key.
    context = encode([PLUGIN, METHOD, session, target, sorted((label(key), peer))])
    return AESGCM(HKDF(algorithm=hashes.SHA256(), length=32, salt=None, info=context).derive(shared))


def seal(cipher, direction, value):
    nonce = os.urandom(12)
    data = cipher.encrypt(nonce, encode(value), direction)
    return base64.b64encode(nonce + data).decode()


def unseal(cipher, direction, packet, limit):
    if not isinstance(packet, str) or not 40 <= len(packet) <= (limit + 32) * 4 // 3 + 4:
        raise ValueError("invalid packet size")
    data = base64.b64decode(packet, validate=True)
    return json.loads(cipher.decrypt(data[:12], data[12:], direction))
