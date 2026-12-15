# Interop run: change lane

85 tests in 70 s on 4 workers. **3 need a look.**

| Verdict | Tests | Meaning |
| --- | ---: | --- |
| pass | 82 | worked first time |
| fail | 3 | failed twice; see phase |

## Failing (3)

| Test | Phase | Last log line |
| --- | --- | --- |
| go-v0.50 x go-v0.45 (webtransport) | dial+handshake | 2026/12/15 11:11:51 Failed to connect to other peer |
| go-v0.51 x go-v0.45 (webtransport) | dial+handshake | 2026/12/15 11:11:54 Failed to connect to other peer |
| go-v0.52 x go-v0.45 (webtransport) | dial+handshake | 2026/12/15 11:11:58 Failed to connect to other peer |

## Where the time goes (container-seconds by family pair)

| Pair | Tests | Seconds | Avg s/test |
| --- | ---: | ---: | ---: |
| go x js | 5 | 96 | 19.3 |
| go x go | 63 | 79 | 1.3 |
| js x go | 7 | 47 | 6.6 |
| rust x go | 5 | 9 | 1.8 |
| go x rust | 5 | 5 | 1.0 |
