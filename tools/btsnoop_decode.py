"""Decode an Android Bluetooth HCI snoop log (btsnoop, H4) into an ATT timeline.

Follows LE connections to one peer (or all), reassembles L2CAP, and prints every
ATT read/write/notification with characteristic names from spec/gatt.yaml. It
also prints the peer's advertising manufacturer data and any SMP (LE pairing)
traffic. Handle-to-UUID mapping comes from the GATT discovery in the log itself.

usage:
    python3 -I tools/btsnoop_decode.py <btsnoop_hci.log> spec/gatt.yaml [AA:BB:CC:DD:EE:FF]

The handle map of each connection goes to stderr. Snoop logs contain pairing
tokens, addresses and location fixes: keep them under captures/ (git-ignored).
"""
import re
import struct
import sys
from datetime import datetime, timedelta, timezone

log_path, spec_path = sys.argv[1], sys.argv[2]
peer_filter = sys.argv[3].upper() if len(sys.argv) > 3 else None

# --- names from spec/gatt.yaml -------------------------------------------------
BASE = "-0000-1000-8000-00805f9b34fb"
names = {}
for m in re.finditer(r"uuid: (0x[0-9A-Fa-f]{4}|[0-9a-f-]{36}), name: (\w+)", open(spec_path).read()):
    u, n = m.groups()
    if u.startswith("0x"):
        u = f"0000{u[2:].lower()}{BASE}"
    names[u] = n
names.setdefault(f"00002902{BASE}", "CCCD")
names.setdefault(f"00002803{BASE}", "CharDecl")
names.setdefault(f"00002800{BASE}", "PrimaryService")


def uuid_str(b):
    if len(b) == 2:
        return f"0000{int.from_bytes(b, 'little'):04x}{BASE}"
    h = b[::-1].hex()
    return f"{h[:8]}-{h[8:12]}-{h[12:16]}-{h[16:20]}-{h[20:]}"


def label(u):
    return names.get(u, u if not u.endswith(BASE) else "0x" + u[4:8].upper())


def printable(b):
    """Printable ASCII up to the first NUL (camera strings are NUL-terminated or padded)."""
    t = b.split(b"\0", 1)[0]
    return t.decode() if t and all(0x20 <= c < 0x7F for c in t) else None


def mfr_data(ad):
    """Manufacturer-specific AD structure (type 0xFF) from advertising data, if any."""
    i = 0
    while i + 1 < len(ad) and ad[i]:
        n, typ = ad[i], ad[i + 1]
        if typ == 0xFF:
            return ad[i + 2:i + 1 + n]
        i += 1 + n
    return None


ATT_OPS = {
    0x01: "ErrorRsp", 0x02: "MtuReq", 0x03: "MtuRsp", 0x04: "FindInfoReq", 0x05: "FindInfoRsp",
    0x06: "FindByTypeReq", 0x07: "FindByTypeRsp", 0x08: "ReadByTypeReq", 0x09: "ReadByTypeRsp",
    0x0A: "ReadReq", 0x0B: "ReadRsp", 0x0C: "ReadBlobReq", 0x0D: "ReadBlobRsp", 0x10: "ReadByGroupReq",
    0x11: "ReadByGroupRsp", 0x12: "WriteReq", 0x13: "WriteRsp", 0x16: "PrepWriteReq", 0x17: "PrepWriteRsp",
    0x18: "ExecWriteReq", 0x19: "ExecWriteRsp", 0x1B: "Notify", 0x1D: "Indicate", 0x1E: "Confirm",
    0x52: "WriteCmd",
}
SMP_OPS = {1: "PairingReq", 2: "PairingRsp", 3: "Confirm", 4: "Random", 5: "Failed", 6: "EncInfo",
           7: "MasterIdent", 8: "IdentInfo", 9: "IdentAddrInfo", 10: "SigningInfo", 11: "SecurityReq",
           12: "PublicKey", 13: "DHKeyCheck"}

# --- btsnoop -------------------------------------------------------------------
data = open(log_path, "rb").read()
assert data[:8] == b"btsnoop\0", "not a btsnoop file"
_, datalink = struct.unpack(">II", data[8:16])
assert datalink == 1002, f"datalink {datalink} not H4"
EPOCH_DELTA = 0x00DCDDB30F2F8000  # µs from year 0 to 1970

conns = {}  # handle -> {"addr":..., "map": {handle: uuid}, "frag": bytes, "need": int}
handles_for_peer = set()
events = []  # (ts, conn_handle, direction, kind, detail)
first_ts = None
last_adv = {}  # address -> last manufacturer data printed

pos = 16
while pos + 24 <= len(data):
    orig, incl, flags, drops, ts = struct.unpack(">IIIIq", data[pos:pos + 24])
    pkt = data[pos + 24:pos + 24 + incl]
    pos += 24 + incl
    t = datetime(1970, 1, 1, tzinfo=timezone.utc) + timedelta(microseconds=ts - EPOCH_DELTA)
    first_ts = first_ts or t
    rx = flags & 1  # 1 = controller -> host (camera -> phone)
    if not pkt:
        continue
    kind = pkt[0]
    if kind == 4 and len(pkt) > 3:  # HCI event
        code = pkt[1]
        if code == 0x3E and pkt[3] in (0x02, 0x0D):  # (extended) advertising report
            reports = []
            q = 5
            try:
                for _ in range(pkt[4]):
                    if pkt[3] == 0x02:
                        addr_b, ln = pkt[q + 2:q + 8], pkt[q + 8]
                        reports.append((addr_b, pkt[q + 9:q + 9 + ln]))
                        q += 10 + ln
                    else:
                        addr_b, ln = pkt[q + 3:q + 9], pkt[q + 23]
                        reports.append((addr_b, pkt[q + 24:q + 24 + ln]))
                        q += 24 + ln
            except IndexError:
                pass
            for addr_b, ad in reports:
                addr = ":".join(f"{b:02X}" for b in addr_b[::-1])
                if peer_filter and addr != peer_filter:
                    continue
                md = mfr_data(ad)
                desc = md.hex(" ") if md else "(no manufacturer data)"
                if last_adv.get(addr) != desc:
                    last_adv[addr] = desc
                    events.append((t, None, "cam adv", "ADVERT", f"{addr} mfr {desc}"))
            continue
        if code == 0x3E and pkt[3] in (0x01, 0x0A):  # LE (Enhanced) Connection Complete
            status, h = pkt[4], struct.unpack("<H", pkt[5:7])[0] & 0x0FFF
            addr = ":".join(f"{b:02X}" for b in pkt[9:15][::-1])
            if status == 0:
                conns[h] = {"addr": addr, "map": {}, "frag": b"", "need": 0, "start": t}
                if not peer_filter or addr == peer_filter:
                    handles_for_peer.add(h)
                    events.append((t, h, "--", "CONNECT", f"{addr} handle 0x{h:03X}"))
        elif code == 0x05 and len(pkt) >= 7:  # Disconnection Complete
            h = struct.unpack("<H", pkt[4:6])[0] & 0x0FFF
            if h in handles_for_peer:
                events.append((t, h, "--", "DISCONNECT", f"reason 0x{pkt[6]:02X}"))
                handles_for_peer.discard(h)
        elif code == 0x08 and len(pkt) >= 7:  # Encryption Change
            h = struct.unpack("<H", pkt[4:6])[0] & 0x0FFF
            if h in handles_for_peer:
                events.append((t, h, "--", "ENCRYPTION", f"status {pkt[3]} on={pkt[6]}"))
        continue
    if kind != 2 or len(pkt) < 5:
        continue
    hf, ln = struct.unpack("<HH", pkt[1:5])
    h, pb = hf & 0x0FFF, (hf >> 12) & 3
    if h not in conns or h not in handles_for_peer:
        continue
    c = conns[h]
    key = "frag_rx" if rx else "frag_tx"
    payload = pkt[5:5 + ln]
    if pb in (0, 2):
        c[key] = payload
    else:
        c[key] = c.get(key, b"") + payload
    buf = c[key]
    if len(buf) < 4:
        continue
    l2len, cid = struct.unpack("<HH", buf[:4])
    if len(buf) < 4 + l2len:
        continue
    pdu, c[key] = buf[4:4 + l2len], b""
    d = "cam->phone" if rx else "phone->cam"
    if cid == 6 and pdu:
        events.append((t, h, d, "SMP " + SMP_OPS.get(pdu[0], hex(pdu[0])), pdu[1:].hex(" ")))
        continue
    if cid != 4 or not pdu:
        continue
    op, body = pdu[0], pdu[1:]
    name = ATT_OPS.get(op, f"0x{op:02X}")
    m = c["map"]
    if op == 0x11 and body:  # Read By Group Type response: services
        n = body[0]
        for i in range(1, len(body) - n + 1, n):
            s, e = struct.unpack("<HH", body[i:i + 4])
            m[s] = ("service", uuid_str(body[i + 4:i + n]))
        continue
    if op == 0x09 and body:  # Read By Type response: char declarations
        n = body[0]
        for i in range(1, len(body) - n + 1, n):
            decl = body[i:i + n]
            if n in (7, 21):
                props, vh = decl[2], struct.unpack("<H", decl[3:5])[0]
                m[vh] = ("char", uuid_str(decl[5:]), props)
        continue
    if op == 0x05 and body:  # Find Information response: descriptors
        fmt = body[0]
        step = 4 if fmt == 1 else 18
        for i in range(1, len(body) - step + 1, step):
            dh = struct.unpack("<H", body[i:i + 2])[0]
            m.setdefault(dh, ("desc", uuid_str(body[i + 2:i + step])))
        continue
    if op in (0x10, 0x08, 0x04):
        continue  # discovery requests; responses above carry the information
    detail = ""
    if op in (0x0A, 0x12, 0x52, 0x1B, 0x1D, 0x0C) and len(body) >= 2:
        ah = struct.unpack("<H", body[:2])[0]
        val = body[2:] if op != 0x0C else b""
        c["last_handle"] = ah
        ent = m.get(ah)
        if ent and ent[0] == "desc":
            # Descriptor: name it after its characteristic (closest value handle below).
            owner = max((k for k, v in m.items() if v[0] == "char" and k < ah), default=None)
            lbl = f"{label(m[owner][1]) if owner else '?'}.{label(ent[1])}"
        else:
            lbl = label(ent[1]) if ent else f"handle 0x{ah:04X}"
        detail = f"{lbl:<26} [{len(val):>3}] {val.hex(' ')}"
        p = printable(val)
        if p:
            detail += f'  "{p}"'
    elif op == 0x0B:
        ah = c.get("last_handle")
        ent = m.get(ah) if ah else None
        lbl = label(ent[1]) if ent else "?"
        detail = f"{lbl:<26} [{len(body):>3}] {body.hex(' ')}"
        p = printable(body)
        if p:
            detail += f'  "{p}"'
    elif op == 0x01 and len(body) >= 4:
        rq, ah, code = body[0], struct.unpack("<H", body[1:3])[0], body[3]
        if code == 0x0A and rq in (0x04, 0x08, 0x10):
            continue  # "Attribute Not Found" just ends a discovery range
        ent = m.get(ah)
        detail = f"{ATT_OPS.get(rq, hex(rq))} on {label(ent[1]) if ent else hex(ah)}: error 0x{code:02X}"
    elif op in (0x02, 0x03):
        detail = f"MTU {struct.unpack('<H', body[:2])[0]}"
    elif op in (0x13, 0x1E):
        detail = ""
    else:
        detail = body.hex(" ")
    events.append((t, h, d, name, detail))

for t, h, d, kind, detail in events:
    rel = (t - first_ts).total_seconds()
    print(f"{rel:9.3f}  {t:%H:%M:%S}  {d:<10} {kind:<11} {detail}")

print("\n# handle map (last connection)", file=sys.stderr)
for h in sorted(conns):
    if conns[h]["addr"] == peer_filter or not peer_filter:
        for ah, ent in sorted(conns[h]["map"].items()):
            extra = f" props=0x{ent[2]:02X}" if len(ent) > 2 else ""
            print(f"  0x{ah:04X} {ent[0]:<7} {label(ent[1])}{extra}", file=sys.stderr)
