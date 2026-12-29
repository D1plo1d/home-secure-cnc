#!/usr/bin/env python3
# SPDX-License-Identifier: AGPL-3.0-or-later
"""Makes `src/bambu.bin`, the authorities that sign Bambu Lab's printers, from their
certificates: `hs_chain`'s bundle, with nothing of them but their names and keys.

    crates/hs-relay/anchors.py ca_cert.pem

With another name after that, it goes there: `tests/maker.bin` is home-safe's
`tools/test-certs/maker-root.der` like that.

The certificates are public: the printers send them, and
https://github.com/Doridian/OpenBambuAPI (examples/ca_cert.pem) has them together. Seen on
2026-12-28 at that repository's commit in `bambu.txt`, which also has each one's SHA-256.
"""
import hashlib
import pathlib
import sys

from cryptography import x509
from cryptography.hazmat.primitives.serialization import Encoding, PublicFormat

here = pathlib.Path(__file__).parent / "src"
anchors = {}
for certificate in x509.load_pem_x509_certificates(pathlib.Path(sys.argv[1]).read_bytes()):
    name = certificate.subject.public_bytes()
    key = certificate.public_key().public_bytes(Encoding.DER, PublicFormat.SubjectPublicKeyInfo)
    # Two of them are there twice: signed by themselves, and by the oldest.
    anchors[hashlib.sha256(name).digest(), key] = certificate.subject.rfc4514_string()
out = (1).to_bytes(4, "big") + bytes([len(anchors)])
for name, key in anchors:
    out += name + (bytes([len(key)]) if len(key) < 256 else b"\0" + len(key).to_bytes(2, "big")) + key
pathlib.Path(sys.argv[2] if len(sys.argv) > 2 else here / "bambu.bin").write_bytes(out)
for (_, key), name in anchors.items():
    print(name, hashlib.sha256(key).hexdigest())
