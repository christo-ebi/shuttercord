"""Decode a Wi-Fi capture of camera traffic into a PTP/IP timeline.

Reads pcap or pcapng. Monitor-mode captures (tools/wifi_capture.sh: 802.11 with
radiotap) keep unencrypted data frames and unwrap LLC/SNAP; phone captures
(PCAPdroid: raw IP; tcpdump on a rooted phone: Ethernet or Linux cooked) start at
IP. Then IPv4 -> TCP, reassembles each TCP direction (dropping 802.11 retries
and TCP retransmissions), and decodes the streams to the camera (default
192.168.0.1) as CIPA PTP/IP packets. Anything that is not CIPA framing is tried
as a USB-style PTP container (libfuji hint) and otherwise hex-dumped.

usage:
    python3 -I tools/wifi_pcap_decode.py <capture.pcap> [spec/ptp.yaml] [--camera 192.168.0.1] [--max-bytes 64]

The live view stream (port 55742) is summarised as one line per second instead of
one per frame.

Standard library only. Captures may contain photos and device names: keep them
under captures/ (git-ignored).
"""
import re
import struct
import sys
import zlib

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
    """Yield (timestamp, linktype, packet) from a pcap or pcapng file."""
    data = open(path, "rb").read()
    if data[:4] == b"\x0a\x0d\x0d\x0a":
        yield from pcapng_frames(data)
        return
    magic = data[:4]
    if magic in (b"\xd4\xc3\xb2\xa1", b"\x4d\x3c\xb2\xa1"):
        e = "<"
    elif magic in (b"\xa1\xb2\xc3\xd4", b"\xa1\xb2\x3c\x4d"):
        e = ">"
    else:
        sys.exit("not a pcap or pcapng file")
    nano = magic in (b"\x4d\x3c\xb2\xa1", b"\xa1\xb2\x3c\x4d")
    linktype = struct.unpack(e + "I", data[20:24])[0]
    pos = 24
    while pos + 16 <= len(data):
        sec, frac, incl, _ = struct.unpack(e + "IIII", data[pos:pos + 16])
        yield sec + frac / (1e9 if nano else 1e6), linktype, data[pos + 16:pos + 16 + incl]
        pos += 16 + incl


def pcapng_frames(data):
    """Enhanced and simple packet blocks, with each interface's link type and clock."""
    e = "<" if data[8:12] == b"\x4d\x3c\x2b\x1a" else ">"
    ifaces = []  # (linktype, seconds per tick)
    pos = 0
    while pos + 12 <= len(data):
        btype, blen = struct.unpack(e + "II", data[pos:pos + 8])
        if blen < 12:
            break
        body = data[pos + 8:pos + blen - 4]
        if btype == 0x0A0D0D0A:  # section header: interfaces restart
            e = "<" if body[:4] == b"\x4d\x3c\x2b\x1a" else ">"
            ifaces = []
        elif btype == 1:  # interface description
            linktype = struct.unpack(e + "H", body[:2])[0]
            tick = 1e-6
            opt = 8
            while opt + 4 <= len(body):
                code, olen = struct.unpack(e + "HH", body[opt:opt + 4])
                if code == 0:
                    break
                if code == 9 and olen >= 1:  # if_tsresol
                    r = body[opt + 4]
                    tick = 2.0 ** -(r & 0x7F) if r & 0x80 else 10.0 ** -r
                opt += 4 + (olen + 3) // 4 * 4
            ifaces.append((linktype, tick))
        elif btype == 6 and ifaces:  # enhanced packet
            iface, hi, lo, cap = struct.unpack(e + "IIII", body[:16])
            linktype, tick = ifaces[iface] if iface < len(ifaces) else ifaces[0]
            yield ((hi << 32) | lo) * tick, linktype, body[20:20 + cap]
        elif btype == 3 and ifaces:  # simple packet (no timestamp)
            yield 0.0, ifaces[0][0], body[4:]
        pos += blen


def ip_packet(linktype, pkt):
    """The IPv4 packet inside a captured frame, or None."""
    if linktype in (101, 228):  # raw IP (PCAPdroid), raw IPv4
        return pkt
    if linktype == 1:  # Ethernet
        return pkt[14:] if pkt[12:14] == b"\x08\x00" else None
    if linktype == 113:  # Linux cooked (SLL)
        return pkt[16:] if pkt[14:16] == b"\x08\x00" else None
    if linktype == 276:  # Linux cooked v2 (SLL2)
        return pkt[20:] if pkt[0:2] == b"\x08\x00" else None
    return None


def ieee80211_payload(linktype, pkt):
    """Return (llc_payload, retry, seqctl, addrs) for an unencrypted data frame, else None."""
    if linktype == 127:  # radiotap
        if len(pkt) < 8:
            return None
        rt_len = struct.unpack("<H", pkt[2:4])[0]
        flags = radiotap_flags(pkt)
        pkt = pkt[rt_len:]
        if flags is not None and flags & 0x10:  # frame ends with its FCS
            if flags & 0x40 or len(pkt) < 4 or \
                    zlib.crc32(pkt[:-4]) != struct.unpack("<I", pkt[-4:])[0]:
                return None  # damaged in the air: bit errors make bogus addresses and data
            pkt = pkt[:-4]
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


def radiotap_flags(pkt):
    """The radiotap Flags field (0x10: FCS at the end, 0x40: bad FCS), if present."""
    present = struct.unpack("<I", pkt[4:8])[0]
    off, word = 8, present
    while word & 0x80000000:  # extended present bitmaps
        word = struct.unpack("<I", pkt[off:off + 4])[0]
        off += 4
    if present & 1:  # TSFT: 8 bytes, 8-aligned
        off = (off + 7) & ~7
        off += 8
    if present & 2 and off < len(pkt):
        return pkt[off]
    return None


def tcp_segments(path):
    seen_80211 = set()
    for ts, lt, pkt in frames(path):
        ip = ip_packet(lt, pkt)
        if ip is None:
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
def drain(st):
    """Move in-order data from pending to chunks; keep the new tail of overlapping
    retransmissions, and drop ones that are entirely old."""
    while True:
        nxt = st["next"]
        if nxt in st["pending"]:
            t, p = st["pending"].pop(nxt)
            st["chunks"].append((t, p))
            st["next"] = (nxt + len(p)) & 0xFFFFFFFF
            continue
        moved = False
        for s in list(st["pending"]):
            behind = (nxt - s) & 0xFFFFFFFF
            if behind < 0x80000000:  # starts before what we have
                t, p = st["pending"].pop(s)
                if behind < len(p):
                    st["pending"][nxt] = (t, p[behind:])
                    moved = True
        if not moved:
            return


def skip_gap(st):
    """Give up on the bytes the capture missed: mark the gap, resume at the next segment."""
    nxt = st["next"]
    s = min(st["pending"], key=lambda s: (s - nxt) & 0xFFFFFFFF)
    st["chunks"].append((st["pending"][s][0], (s - nxt) & 0xFFFFFFFF))
    st["next"] = s
    drain(st)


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
    drain(st)
    # A hole that 64 later segments wait behind was missed by the capture, not reordered.
    if len(st["pending"]) > 64:
        skip_gap(st)

for st in streams.values():
    while st["pending"]:
        skip_gap(st)


# --- PTP/IP decoding -----------------------------------------------------------------
def decode_stream(chunks):
    """Yield (ts, text) per packet found in a reassembled stream. Integer chunks are
    gaps (bytes the capture missed); decoding resumes at the next plausible packet."""
    runs, cur = [], []
    for t, p in chunks:
        if isinstance(p, int):
            runs.append(cur)
            cur = []
            runs.append((t, p))
        else:
            cur.append((t, p))
    runs.append(cur)
    after_gap = False
    for run in runs:
        if isinstance(run, tuple):
            yield run[0], f"[gap: {run[1]} bytes not captured]"
            after_gap = True
            continue
        yield from decode_run(run, after_gap)


SYNC = re.compile(rb"[\x00-\xff]{4}[\x01-\x04]\x00", re.S)


def plausible(buf, pos):
    """Does a USB-style PTP container (or a CIPA packet) start at pos?"""
    if pos + 12 > len(buf):
        return False
    length, ctype, code = struct.unpack("<IHH", buf[pos:pos + 8])
    if ctype == 1:
        return 12 <= length <= 32 and length % 4 == 0 and code >> 12 in (1, 9)
    if ctype == 3:
        return 12 <= length <= 32 and code >> 12 in (2, 0xA)
    if ctype == 2:
        return 12 <= length < 1 << 28 and code >> 12 in (1, 9)
    if ctype == 4:
        return 12 <= length <= 32 and code >> 12 in (4, 0xC)
    return False


def decode_run(chunks, resync):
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
    if resync:
        found = next((m.start() for m in SYNC.finditer(buf) if plausible(buf, m.start())), None)
        if found is None:
            if buf:
                yield time_at(0), f"[{len(buf)} bytes after the gap, no packet start found]"
            return
        if found:
            yield time_at(0), f"[skipped {found} bytes to resync]"
        pos = found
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
LIVE_VIEW_PORT = 55742


def live_view_summary(chunks):
    """The live view stream in brief: bytes per second (gaps are bytes not captured)."""
    data = [(t, p) for t, p in chunks if not isinstance(p, int)]
    if not data:
        return
    gaps = sum(p for _, p in chunks if isinstance(p, int))
    total = sum(len(p) for _, p in data)
    yield data[0][0], f"live view: {total} bytes captured, {gaps} missed"
    per_second = {}
    for t, p in data:
        s = per_second.setdefault(int(t), [t, 0])
        s[1] += len(p)
    for sec in sorted(per_second):
        t, b = per_second[sec]
        yield t, f"live view: {b} bytes this second"


for key, st in streams.items():
    direction = "cam->phone" if key[0] == camera else "phone->cam"
    port = key[1] if key[0] == camera else key[3]
    decoded = live_view_summary(st["chunks"]) if key[0] == camera and port == LIVE_VIEW_PORT \
        else decode_stream(st["chunks"])
    for ts, text in decoded:
        lines.append((ts, f"{direction} :{port}", text))
lines.sort(key=lambda x: x[0])
if not lines:
    sys.exit(f"no TCP traffic to/from {camera} found (wrong channel, or no unencrypted data frames?)")
t0 = lines[0][0]
for ts, who, text in lines:
    print(f"{ts - t0:9.3f}  {who:<34} {text}")
