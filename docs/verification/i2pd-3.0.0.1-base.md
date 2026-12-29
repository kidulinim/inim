# i2pd-hardened 3.0.0.1-hardened3: the names INIM relies on, checked in the sources

The base of the fork since 2026-12-24 (owner decision;
[why and what changed](../plans/i2pd-base-3.0.0.1.md)). This record repeats for it
the source-level check made for the first base
([i2pd-2.61.0-phase0.md](i2pd-2.61.0-phase0.md)). What the router does at run time is
proved by the stand in CI, not here.

Source: `github.com/kidulinim/i2pd-hardened`, commit
`1c416e1e5cb857eedc9f899d42deb95b06148fe9` (BSD-3-Clause), without the fork's patches. First
checked on 2026-12-24 on `3.0.0.1-hardened2` (`a9e389b9`); on 2026-12-29 again: the same names,
other lines, and nothing changed in `Datagram.h` and `Datagram.cpp`.

## Appendix B: I2CP options

| Option | In the sources | Where |
|---|---|---|
| `i2cp.leaseSetType` | yes | `libi2pd/Destination.h:85` `I2CP_PARAM_LEASESET_TYPE` |
| `i2cp.leaseSetEncType` | yes | `libi2pd/Destination.h:87` `I2CP_PARAM_LEASESET_ENCRYPTION_TYPE` |
| `i2cp.leaseSetPrivKey` | yes | `libi2pd/Destination.h:88` `I2CP_PARAM_LEASESET_PRIV_KEY`; the fork refuses it (F-1, F-11) |
| `i2cp.leaseSetAuthType` | yes | `libi2pd/Destination.h:89` `I2CP_PARAM_LEASESET_AUTH_TYPE` |
| `i2cp.leaseSetClient.dh.nnn` | yes, group | `libi2pd/Destination.h:90` `I2CP_PARAM_LEASESET_CLIENT_DH`; `ReadAuthKey` in `Destination.cpp` |
| `i2cp.leaseSetClient.psk.nnn` | yes, group, not used | `libi2pd/Destination.h:91` `I2CP_PARAM_LEASESET_CLIENT_PSK` |
| `i2cp.leaseSetSecret` | **no** | no occurrence in the tree, as in 2.61.0 |

## F-9: Datagram2 (protocol 19) and Datagram3 (protocol 20)

- `libi2pd/Datagram.h`: `eDatagramV1`, `eDatagramV2`, `eDatagramV3`;
  `DATAGRAM2_FLAG_OPTIONS`, `DATAGRAM2_FLAG_OFFLINE_SIGNATURE`, `DATAGRAM3_FLAG_OPTIONS`;
  `HandleDatagram2`, `HandleDatagram3`.
- `libi2pd/Datagram.cpp`: `HandleDataMessagePayload` dispatches `PROTOCOL_TYPE_RAW`,
  `PROTOCOL_TYPE_DATAGRAM3`, `PROTOCOL_TYPE_DATAGRAM` and `PROTOCOL_TYPE_DATAGRAM2` to
  their handlers.
