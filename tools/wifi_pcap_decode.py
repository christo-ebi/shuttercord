"""Decode a monitor-mode Wi-Fi capture (tools/wifi_capture.sh) into a PTP/IP timeline.

Reads a pcap of 802.11 frames (radiotap), keeps unencrypted data frames, unwraps
LLC/SNAP -> IPv4 -> TCP, reassembles each TCP direction (dropping 802.11 retries
and TCP retransmissions), and decodes the streams to the camera (default
192.168.0.1) as CIPA PTP/IP packets. Anything that is not CIPA framing is tried
as a USB-style PTP container (libfuji hint) and otherwise hex-dumped.

usage:
    python3 -I tools/wifi_pcap_decode.py <capture.pcap> [spec/ptp.yaml] [--camera 192.168.0.1] [--max-bytes 64]

Standard library only. Captures may contain photos and device names: keep them
under captures/ (git-ignored).
"""
import re
import struct
import sys

args = [a for a in sys.argv[1:]]
camera = "192.168.0.1"
max_bytes = 64
if "--camera" in args:
    i = args.index("--camera")
    camera = args[i + 1]
    del args[i:i + 2]
if "--max-bytes" in args:
    i = args.index("--max-bytes")
    max_bytes = int(args[i + 1])
    del args[i:i + 2]
if not args:
    sys.exit(__doc__)
pcap_path = args[0]
spec_path = args[1] if len(args) > 1 else "spec/ptp.yaml"

# --- PTP names from spec/ptp.yaml ---------------------------------------------
names = {"operations": {}, "responses": {}, "events": {}}
try:
    section = None
    for line in open(spec_path):
        if not line.startswith(" ") and line.strip().endswith(":"):
            section = line.strip()[:-1]
        m = re.search(r"code: 0x([0-9A-Fa-f]+), name: (\w+)", line)
        if m and section in names:
            names[section][int(m.group(1), 16)] = m.group(2)
except OSError:
    pass


def nm(kind, code):
    return names[kind].get(code, f"0x{code:04X}")


CIPA = {1: "InitCommandRequest", 2: "InitCommandAck", 3: "InitEventRequest", 4: "InitEventAck",
        5: "InitFail", 6: "OperationRequest", 7: "OperationResponse", 8: "Event", 9: "StartData",
        10: "Data", 11: "Cancel", 12: "EndData", 13: "ProbeRequest", 14: "ProbeResponse"}


def hexs(b):
    s = b[:max_bytes].hex(" ")
    return s + (f" …(+{len(b) - max_bytes})" if len(b) > max_bytes else "")


def utf16z(b):
    end = 0
    while end + 1 < len(b) and b[end:end + 2] != b"\0\0":
        end += 2
    return b[:end].decode("utf-16-le", "replace"), end + 2


# --- pcap -> TCP segments -----------------------------------------------------------
def frames(path):
    data = open(path, "rb").read()
    magic = data[:4]
    if magic in (b"\xd4\xc3\xb2\xa1", b"\x4d\x3c\xb2\xa1"):
        e = "<"
    elif magic in (b"\xa1\xb2\xc3\xd4", b"\xa1\xb2\x3c\x4d"):
        e = ">"
    else:
        sys.exit("not a pcap file (pcapng is not supported; tcpdump -w writes pcap)")
    nano = magic in (b"\x4d\x3c\xb2\xa1", b"\xa1\xb2\x3c\x4d")
    linktype = struct.unpack(e + "I", data[20:24])[0]
    pos = 24
    while pos + 16 <= len(data):
        sec, frac, incl, _ = struct.unpack(e + "IIII", data[pos:pos + 16])
        yield sec + frac / (1e9 if nano else 1e6), linktype, data[pos + 16:pos + 16 + incl]
        pos += 16 + incl


def ieee80211_payload(linktype, pkt):
    """Return (llc_payload, retry, seqctl, addrs) for an unencrypted data frame, else None."""
    if linktype == 127:  # radiotap
        if len(pkt) < 4:
            return None
        rt_len = struct.unpack("<H", pkt[2:4])[0]
        pkt = pkt[rt_len:]
    elif linktype != 105:  # plain 802.11
        return None
    if len(pkt) < 24:
        return None
    fc = struct.unpack("<H", pkt[:2])[0]
    ftype, subtype, flags = (fc >> 2) & 3, (fc >> 4) & 0xF, fc >> 8
    if ftype != 2 or subtype & 0x4:  # not data, or null-data
        return None
    if flags & 0x40:  # protected
        return None
    hdr = 24
    if flags & 0x03 == 0x03:
        hdr += 6  # 4-address frame
    if subtype & 0x8:
        hdr += 2  # QoS control
        if flags & 0x80:
            hdr += 4  # HT control
    seqctl = struct.unpack("<H", pkt[22:24])[0]
    return pkt[hdr:], bool(flags & 0x08), seqctl, pkt[4:22]


def tcp_segments(path):
    seen_80211 = set()
    for ts, lt, pkt in frames(path):
        r = ieee80211_payload(lt, pkt)
        if not r:
            continue
        llc, retry, seqctl, addrs = r
        if retry and (addrs, seqctl) in seen_80211:
            continue
        seen_80211.add((addrs, seqctl))
        if llc[:8] != b"\xaa\xaa\x03\x00\x00\x00\x08\x00":  # SNAP / IPv4
            continue
        ip = llc[8:]
        if len(ip) < 20 or ip[0] >> 4 != 4 or ip[9] != 6:
            continue
        ihl = (ip[0] & 0xF) * 4
        total = struct.unpack(">H", ip[2:4])[0]
        src, dst = ".".join(map(str, ip[12:16])), ".".join(map(str, ip[16:20]))
        tcp = ip[ihl:total]
        if len(tcp) < 20:
            continue
        sport, dport, seq = struct.unpack(">HHI", tcp[:8])
        off = (tcp[12] >> 4) * 4
        flags = tcp[13]
        yield ts, (src, sport, dst, dport), seq, flags, tcp[off:]


# --- reassembly ----------------------------------------------------------------------
streams = {}  # (src,sport,dst,dport) -> {"next": seq, "chunks": [(ts, bytes)], "syn": ts}
events = []
for ts, key, seq, flags, payload in tcp_segments(pcap_path):
    if camera not in (key[0], key[2]):
        continue
    st = streams.setdefault(key, {"next": None, "chunks": [], "pending": {}})
    if flags & 0x02:  # SYN
        st["next"] = (seq + 1) & 0xFFFFFFFF
        events.append((ts, key, "SYN" + ("-ACK" if flags & 0x10 else ""), b""))
        continue
    if flags & 0x05:  # FIN / RST
        events.append((ts, key, "FIN" if flags & 0x01 else "RST", b""))
    if not payload:
        continue
    if st["next"] is None:
        st["next"] = seq  # capture started mid-connection
    st["pending"][seq] = (ts, payload)
    while st["next"] in st["pending"]:
        t, p = st["pending"].pop(st["next"])
        st["chunks"].append((t, p))
        st["next"] = (st["next"] + len(p)) & 0xFFFFFFFF
    # Drop retransmissions of data we already have.
    for s in [s for s in st["pending"] if ((st["next"] - s) & 0xFFFFFFFF) < 0x80000000]:
        st["pending"].pop(s)


# --- PTP/IP decoding -----------------------------------------------------------------
def decode_stream(chunks):
    """Yield (ts, text) per packet found in a reassembled stream."""
    buf, times = b"", []
    for t, p in chunks:
        times.append((len(buf), t))
        buf += p

    def time_at(off):
        best = times[0][1] if times else 0
        for o, t in times:
            if o <= off:
                best = t
        return best

    pos = 0
    while pos + 8 <= len(buf):
        length, kind = struct.unpack("<II", buf[pos:pos + 8])
        if length < 8:
            yield time_at(pos), f"bad length {length}: {hexs(buf[pos:])}"
            return
        if pos + length > len(buf):
            yield time_at(pos), f"truncated {CIPA.get(kind, kind)} ({len(buf) - pos}/{length} bytes): {hexs(buf[pos:])}"
            return
        body = buf[pos + 8:pos + length]
        t = time_at(pos)
        if kind in CIPA:
            yield t, f"{CIPA[kind]:<18} [{length:>6}] {describe_cipa(kind, body)}"
        else:
            # Not CIPA: try a USB-style PTP container (u32 len, u16 type 1-4, u16 code, u32 tid).
            ctype, code, tid = struct.unpack("<HHI", buf[pos + 4:pos + 12]) if length >= 12 else (0, 0, 0)
            if 1 <= ctype <= 4 and length >= 12:
                k = {1: "Command", 2: "Data", 3: "Response", 4: "Event"}[ctype]
                section = {1: "operations", 2: "operations", 3: "responses", 4: "events"}[ctype]
                params = buf[pos + 12:pos + length]
                yield t, f"PTP {k:<14} [{length:>6}] {nm(section, code)} tid {tid}  {hexs(params)}"
            else:
                yield t, f"unknown type {kind} [{length}] {hexs(body)}"
        pos += length
    if pos < len(buf):
        yield time_at(pos), f"trailing {len(buf) - pos} bytes: {hexs(buf[pos:])}"


def u32s(b):
    return [struct.unpack("<I", b[i:i + 4])[0] for i in range(0, len(b) - len(b) % 4, 4)]


def describe_cipa(kind, b):
    try:
        if kind == 1:
            name, n = utf16z(b[16:])
            ver = b[16 + n:16 + n + 4]
            return f"guid {b[:16].hex()} name {name!r} version {ver.hex(' ')}  rest {hexs(b[16 + n + 4:])}"
        if kind == 2:
            conn = struct.unpack("<I", b[:4])[0]
            name, n = utf16z(b[20:])
            return f"conn {conn} guid {b[4:20].hex()} name {name!r} version {b[20 + n:24 + n].hex(' ')}"
        if kind in (3, 5):
            return f"value 0x{struct.unpack('<I', b[:4])[0]:08X}  rest {hexs(b[4:])}"
        if kind == 6:
            phase, code, tid = struct.unpack("<IHI", b[:10])
            return f"{nm('operations', code)} tid {tid} data-phase {phase} params {[hex(p) for p in u32s(b[10:])]}"
        if kind == 7:
            code, tid = struct.unpack("<HI", b[:6])
            return f"{nm('responses', code)} tid {tid} params {[hex(p) for p in u32s(b[6:])]}"
        if kind == 8:
            code, tid = struct.unpack("<HI", b[:6])
            return f"{nm('events', code)} tid {tid} params {[hex(p) for p in u32s(b[6:])]}"
        if kind == 9:
            tid, total = struct.unpack("<IQ", b[:12])
            return f"tid {tid} total {total}"
        if kind in (10, 12):
            tid = struct.unpack("<I", b[:4])[0]
            return f"tid {tid} [{len(b) - 4}] {hexs(b[4:])}"
    except struct.error:
        pass
    return hexs(b)


# --- output ---------------------------------------------------------------------------
lines = []
for ts, key, what, _ in events:
    lines.append((ts, f"{key[0]}:{key[1]} -> {key[2]}:{key[3]}", what))
for key, st in streams.items():
    direction = "cam->phone" if key[0] == camera else "phone->cam"
    port = key[1] if key[0] == camera else key[3]
    for ts, text in decode_stream(st["chunks"]):
        lines.append((ts, f"{direction} :{port}", text))
lines.sort(key=lambda x: x[0])
if not lines:
    sys.exit(f"no TCP traffic to/from {camera} found (wrong channel, or no unencrypted data frames?)")
t0 = lines[0][0]
for ts, who, text in lines:
    print(f"{ts - t0:9.3f}  {who:<34} {text}")
