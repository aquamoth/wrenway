"""Extract the GS1900 interface layout and port observations without copying private values."""

import json
from pathlib import Path
import struct
import sys


def layout(path):
    rows = {}
    for line in path.read_bytes().splitlines():
        key, _, value = line.partition(b" = ")
        rows[key] = value.strip()

    def column(oid):
        prefix = b".1.3.6.1.2.1." + oid + b"."
        return {int(k[len(prefix):]): v for k, v in rows.items() if k.startswith(prefix)}

    def address(value):
        if not value.startswith(b"Hex-STRING:"):
            raise ValueError("expected a hexadecimal hardware address")
        raw = bytes.fromhex(value.split(b":")[1].decode())
        if len(raw) != 6:
            raise ValueError("expected six octets")
        return int.from_bytes(raw, "big")

    base = address(column(b"17.1.1")[0])
    kinds = column(b"2.2.1.3")
    addresses = column(b"2.2.1.6")
    status = column(b"2.2.1.8")
    speeds = column(b"31.1.1.1.15")
    links = []
    bridge = column(b"17.1.4.1.2")
    offsets, aggregates = [], {}
    for index, kind in sorted(kinds.items()):
        if bridge.get(index) != b"INTEGER: %d" % index:
            raise ValueError("bridge and interface indices differ")
        mac = address(addresses[index])
        if kind == b"INTEGER: 6" and index == len(offsets) + 1 and 0 <= mac - base <= 255:
            offsets.append(mac - base)
            speed = int(speeds[index].removeprefix(b"Gauge32: "))
            if speed not in (0, 10, 100, 1000, 2500, 10000):
                raise ValueError("unexpected link speed")
            links.append(speed if status[index] == b"INTEGER: 1" else None)
        elif kind == b"INTEGER: 161" and status[index] == b"INTEGER: 6" and 1 <= index <= 65535:
            aggregates[index] = bool(mac)
        else:
            raise ValueError("unsupported interface layout")
    if not offsets:
        raise ValueError("no physical ports")
    services = int(column(b"1.7")[0].removeprefix(b"INTEGER: "))
    if not 0 <= services <= 127:
        raise ValueError("invalid sysServices")
    return base, offsets, aggregates, services, links


def lldp(frame):
    # Rebuild a frame from safe TLVs only. Never copy descriptions, addresses
    # or the vendor extensions that carry inventory and serial numbers.
    fields = {}
    while frame:
        header = int.from_bytes(frame[:2], "big")
        kind, length = divmod(header, 512)
        value, frame = frame[2:2+length], frame[2+length:]
        if not kind:
            break
        if kind == 2 and value[:1] == b"\x07" and value[1:].isdigit() and length <= 5:
            fields["port"] = int(value[1:])
        if (kind, length) == (3, 2):
            fields["ttl"] = int.from_bytes(value, "big")
        if (kind, length) == (7, 4):
            fields["capabilities"] = list(value)
        if (kind, length) == (127, 9) and value.startswith(bytes.fromhex("00120f01")):
            fields["phy"] = list(value[4:])
    return fields


def observations(path, base):
    events, sources, requested = [], set(), set()
    neighbour = None
    with path.open("rb") as capture:
        header = capture.read(24)
        if header[:4] != bytes.fromhex("d4c3b2a1") or header[20:] != struct.pack("<I", 1):
            raise ValueError("expected little-endian Ethernet pcap with microsecond timestamps")
        while record := capture.read(16):
            seconds, micros, size, _ = struct.unpack("<4I", record)
            frame = capture.read(size)
            if len(frame) != size:
                raise ValueError("truncated packet")
            if frame[12:17] == bytes.fromhex("88cc020704") and int.from_bytes(frame[17:23], "big") == base:
                offset = int.from_bytes(frame[6:12], "big") - base
                if not 0 <= offset <= 255:
                    raise ValueError("unexpected LLDP source")
                sources.add(offset)
                if neighbour is None:
                    neighbour = lldp(frame[23:])
            # Ethernet, IPv4 without options, UDP, BOOTP. Match the client hardware
            # address in both directions so other clients on the cable are excluded.
            if (frame[12:15] != bytes.fromhex("080045") or frame[23:24] != b"\x11"
                    or frame[34:38] not in (b"\x00D\x00C", b"\x00C\x00D")
                    or int.from_bytes(frame[70:76], "big") != base
                    or frame[278:282] != bytes.fromhex("63825363")):
                continue
            if frame[282:284] != b"\x35\x01":
                raise ValueError("expected DHCP message type first")
            event = {1: "discover", 2: "offer", 3: "request", 5: "ack", 6: "nak"}[frame[284]]
            if event == "request" and any(frame[54:58]):
                options = frame[285:]
                while options and options[0] != 255:
                    if options[0] == 0:
                        options = options[1:]
                        continue
                    length = options[1]
                    if options[0] == 55:
                        requested.add(tuple(options[2:2+length]))
                    options = options[2+length:]
                event = "rebind" if frame[:6] == b"\xff" * 6 else "renew"
            now = seconds * 1000 + micros // 1000
            if not events:
                start = now
            events.append([now - start, event])
    if not events or not sources or len(requested) != 1:
        raise ValueError("expected LLDP and one DHCP renewal option list")
    return dict(lldp=neighbour, lldp_source_offsets=sorted(sources), requested_options=requested.pop(), dhcp_ms=events)


def record(factory, configured, capture):
    base, offsets, factory_rows, services, factory_links = layout(factory)
    other, configured_offsets, configured_rows, configured_services, configured_links = layout(configured)
    if (other, configured_offsets, configured_services) != (base, offsets, services):
        raise ValueError("factory and configured layouts differ")
    return dict(services=services, port_address_offsets=offsets, factory_aggregates=factory_rows,
                factory_links=factory_links, configured_links=configured_links,
                configured_aggregates=configured_rows, **observations(capture, base))


if __name__ == "__main__":
    if len(sys.argv) != 4:
        sys.exit("usage: record.py FACTORY_WALK CONFIGURED_WALK PORT_PCAP")
    print(json.dumps(record(*map(Path, sys.argv[1:])), indent=2))
