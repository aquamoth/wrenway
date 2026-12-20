# Device profiles

The GS1900-10HP profile comes from the two numeric SNMP walks and Ethernet
capture taken on the box on 2026-12-06 (#198). Keep originals outside the
checkout, under a private per-model, per-date capture directory. Retain the
originals so a new field can be extracted later. To reproduce this profile,
set `capture` to that directory and run from here with Python 3.9 or newer.

```sh
python3 record.py "$capture/factory-snmpwalk.txt" "$capture/snmpwalk-set-up.txt" \
    "$capture/port2.pcap" > candidate.json && diff -u gs1900-10hp.json candidate.json
```

The recorder accepts numeric Net-SNMP output with hexadecimal addresses and
classic little-endian Ethernet pcap. It exports only a projection of the walks.
Port addresses are offsets from the bridge address. Each aggregate index maps
to whether its address is nonzero. The recorder checks that these are inactive
aggregates and that bridge and interface indices agree. The simulator supplies
current port links, speeds and learned addresses. The engine test uses the
hand-configured interface table with the test agent's default community.

LLDP source offsets are relative to the chassis address. DHCP events are
milliseconds from the first matching packet, including replies, filtered by
the client's hardware address. The long gap in the capture does not establish
a retry interval. There is no recorded NAK or broadcast rebind. These events
describe the capture only and are not yet replayed by the behaviour suite.
Never add raw frames, arbitrary walk strings or unfiltered OIDs to a profile.
