# Interop run: pr lane

26 tests in 81 s on 4 workers. **4 need a look.**

| Verdict | Tests | Meaning |
| --- | ---: | --- |
| pass | 20 | worked first time |
| fail | 2 | failed twice; see phase |
| timeout | 2 | dialer did not finish in time, twice |
| known-fail | 1 | listed in expectations.yaml and still failing |
| unsupported | 1 | an image said it does not support this combination |

## Failing (4)

| Test | Phase | Last log line |
| --- | --- | --- |
| rust-v0.56 x go-v0.52 (tcp, tls, yamux) | listen | injected: listener hangs without listening |
| go-v0.52 x rust-v0.56 (quic-v1) | dial+handshake | injected: random dialer failure |
| go-v0.52 x go-v0.52 (tcp, tls, yamux) | listen | injected: listener hangs without listening |
| go-v0.52 x go-v0.52 (ws, tls, yamux) | dial+handshake | injected: dialer crashes before dialing |

## Unsupported combinations (1)

| Test | Phase | Last log line |
| --- | --- | --- |
| go-v0.52 x go-v0.52 (webtransport) | exit code 127 | transport webtransport not supported by this build |

## Where the time goes (container-seconds by family pair)

| Pair | Tests | Seconds | Avg s/test |
| --- | ---: | ---: | ---: |
| go x go | 9 | 67 | 7.4 |
| rust x go | 5 | 64 | 12.8 |
| js x go | 4 | 31 | 7.7 |
| go x js | 3 | 25 | 8.3 |
| go x rust | 5 | 4 | 0.9 |
