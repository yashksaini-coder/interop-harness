# Milestone 5 check: Failures screen with injected failures (Dec 16, 2026, sandbox)

Done-when from the plan: the Failures screen checked with injected failures.

## The failures

`faulty-go/` is a sandbox-only implementation: the go-v0.52 image behind `fault.sh`, which
- exits 127 on webtransport (as an implementation without that transport would),
- crashes the dialer on ws + tls,
- hangs the listener on tcp + tls without ever listening,
- fails the quic-v1 dialer at random (to get a flaky test).

It was added to a copy of unified-testing's `transport/images.yaml` as a `local` image and
built by peermatrix from source. Docker was capped to 2 vCPU / 8 GB as in `measurements/m4/`.

```sh
peermatrix run --repo ut-fault --ids faulty-go,go-v0.52 \
  --transport-select 'tcp|ws|quic-v1|webtransport' --timeout 20 --workers 2 \
  --out m5run --store m5store.jsonl
```

26 tests in 91 s: 19 pass, 2 fail (dial+handshake, the ws + tls dialer crash), 3 timeout
(listen: the two tcp + tls hangs, and go-v0.52 dialing a faulty-go webtransport listener),
2 unsupported (faulty-go dialing webtransport). The random quic-v1 failures happened to pass
on both tests, so no flaky verdict this time. `store.jsonl` holds the 26 results plus the rerun
below.

## The screens in a real terminal

`pty/` holds 140x36 screens from `peermatrix tui` with `--out m5run` (the run above) and
`--expectations m5exp.yaml` (not there at first):

- `01`: `6` opens the Failures screen on the last saved run: 5 of 26 tests need a look, fails
  first. The first one's pair, both image ids, the repro command, both attempts (dialer exit
  1, 168 / 161 ms to listen), the Redis key of attempt 2, and the logs side by side: the
  dialer's "injected: dialer crashes before dialing" next to the listener's multiaddr.
- `03`: the tcp + tls listener hang: timeout in listen after 20.6 s on both attempts, the
  listener log showing "injected: listener hangs without listening".
- `04`: `Tab` steps to attempt 1 (its own Redis key).
- `07`: `c` copied the repro command. The terminal received the OSC 52 sequence
  (`\x1b]52;c;...`) once.
- `08`, `09`: `m`, then `m` again, added a known-fail rule to `m5exp.yaml`
  (`expectations-after-m.yaml`).
- `10`, `11`: `r` reran the test: 1 test, `known-fail`, in 3 s; `Enter` on it shows
  "Expected to fail (marked in peermatrix on 2026-12-16: fail in dial+handshake)".
- `12`: `v` cycles the filter.

## Found

- A listener that exits 127 is reported as a listen timeout after the full timeout (20 s,
  twice), not as unsupported, because the dialer is still waiting for its address and the
  timeout is checked first. When the dialer exits 127 the verdict is unsupported, as it should
  be. Left as is and listed under "Not done yet" in the main README.
- A rerun from the TUI writes its `results.json` into the same `--out` folder, so after `r`
  the "last run" on the next start is that one test. The result store keeps all 27 results;
  milestone 6 (History) reads the store. `rerun-results.json` is that one-test file.
