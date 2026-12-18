# Interop run: pr lane

26 tests in 111 s on 4 workers. **3 need a look.**

| Verdict | Tests | Meaning |
| --- | ---: | --- |
| pass | 20 | worked first time |
| fail | 1 | failed twice; see phase |
| timeout | 2 | dialer did not finish in time, twice |
| flaky | 1 | failed, then passed on the rerun |
| known-fail | 1 | listed in expectations.yaml and still failing |
| unsupported | 1 | an image said it does not support this combination |

## Failing (3)

| Test | Phase | Last log line |
| --- | --- | --- |
| rust-v0.56 x go-v0.52 (tcp, tls, yamux) | listen | injected: listener hangs without listening |
| go-v0.52 x go-v0.52 (tcp, tls, yamux) | listen | injected: listener hangs without listening |
| go-v0.52 x go-v0.52 (ws, tls, yamux) | dial+handshake | injected: dialer crashes before dialing |

## Flaky (passed on rerun) (1)

| Test | Phase | Last log line |
| --- | --- | --- |
| go-v0.52 x go-v0.52 (quic-v1) | dial+handshake | 2026/12/15 09:21:47 Other peer multiaddr is:  /ip4/172.18.0.5/udp/47808/quic-v1/p2p/12D3KooWSAoVV3QDS6U7qcEjXCbhohg3vfKwmaSHDFHnyFjDUqks |

## Unsupported combinations (1)

| Test | Phase | Last log line |
| --- | --- | --- |
| go-v0.52 x go-v0.52 (webtransport) | exit code 127 | transport webtransport not supported by this build |

## Where the time goes (container-seconds by family pair)

| Pair | Tests | Seconds | Avg s/test |
| --- | ---: | ---: | ---: |
| go x go | 9 | 99 | 11.0 |
| rust x go | 5 | 95 | 19.0 |
| js x go | 4 | 32 | 7.9 |
| go x js | 3 | 23 | 7.6 |
| go x rust | 5 | 5 | 0.9 |
