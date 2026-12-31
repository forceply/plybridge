#!/usr/bin/env python3
"""Synthetic stored CBV from generated classic family; no real user data."""
from pathlib import Path
from struct import pack, pack_into
root = Path(__file__).resolve().parents[2] / "crates/conversion/tests/fixtures/native"
members = sorted((root / "classic").glob("synthetic-classic.*"))
header = b"\x08\x00" + pack("<H", len(members)) + b"\xad\x00\x03\x00"
table, pool = bytearray(), bytearray()
for path in members:
    raw = path.read_bytes()
    stream = b"".join(pack("<HH",len(raw[i:i+65534])+1,0xA5A5)+b"\0"+raw[i:i+65534] for i in range(0,len(raw),65534))
    rec=bytearray(173)
    name=path.name.encode()
    rec[:len(name)]=name
    offset=8+173*len(members)+len(pool)
    pack_into("<III",rec,128,offset,len(stream),len(raw))
    rec[140:149]=bytes.fromhex("0170b3340180b14f01")
    pack_into("<IIQQ",rec,149,offset,0,len(stream),len(raw))
    table.extend(rec)
    pool.extend(stream)
(root / "synthetic.cbv").write_bytes(header+table+pool)
