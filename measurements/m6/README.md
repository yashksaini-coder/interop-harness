# Milestone 6: History and flakes from the result store

Done when (from the plan): flaky pairs found across repeated runs.

## The runs

Sandbox, Docker in a 2 vCPU / 8 GB cgroup (the medium instance size). `ut-fault` is a copy of
unified-testing with one extra implementation, `faulty-go`: go-v0.52 wrapped by a shell script
that injects failures (`fault-v1.sh`, then `fault-v2.sh`). `runs.sh` ran the same 22 tests
(faulty-go and go-v0.52, tcp / ws / wss / quic-v1) seven times into one fresh store:

```sh
peermatrix run --repo ut-fault --ids faulty-go,go-v0.52 --transport-select 'tcp|ws|quic-v1' \
  --timeout 10 --workers 2 --store m6store.jsonl --out m6/runN
```

- Runs 1-4 with `fault-v1.sh`: webtransport exits 127, the ws + tls dialer crashes, the
  tcp + tls listener hangs, and a quic-v1 dialer fails at random half the time.
- Before run 5 the script became `fault-v2.sh`: the ws + tls crash is gone and a tcp + noise
  dialer crash is new. That changes the faulty-go image's fingerprint, so run 5 rebuilt it.
- Each run took 33-35 s (`runs.log`). `store.jsonl` is the store after run 7 (154 lines,
  66 KB, about 440 bytes a result).

## What history found

`history.txt` (`peermatrix history`, the default "needs a look" filter) and `history-all.txt`
(`--all`):

- **Flaky:** both quic-v1 tests with a faulty-go dialer. faulty-go x faulty-go failed 2 of the
  3 runs on the new image (67%); faulty-go x go-v0.52 passed on a retry in 1 of 3 (33%). The
  trail shows earlier flakes too, but the rate counts only runs on the images of the newest run.
- **Broke:** both tcp + noise tests with a faulty-go dialer: pass -> fail "when the faulty-go
  image changed (dialer)" (faulty-go x faulty-go says "when the faulty-go image changed", as
  both sides are that image).
- **Fixed:** both ws + tls tests with a faulty-go dialer: fail -> pass when the faulty-go image
  changed.
- **Failing:** the two tcp + tls tests with a faulty-go listener (timeout every run).
- The other 14 tests pass every run. Webtransport tests were not selected.

`history.json` is the same as `--json` (schema `peermatrix/history/v1`): each test's status,
flake rate as `[bad, counted]`, the flip with old and new fingerprints, and verdicts newest first.

## The screen in a real terminal

`pty/` holds 140x36 screens from `peermatrix tui --repo ut-fault --store <copy of store.jsonl>`:

- `01`: `7` opens History: 6 of 22 tests need a look, 7 runs, 2 flaky. The flaky quic test's
  runs, newest first, with `← image changed` on the first run on the new faulty-go image.
- `03`: a broke test: "fail since 12-16 18:32, when the faulty-go image changed".
- `04`, `05`, `08`: `v` to flaky (2 tests), changed (2 broke, 2 fixed) and every test (22).
- `07`: a fixed test.
- `10`, `11`: back on flaky, `R` reruns the 2 flaky tests (both failed this time).
- `12`: back on History: 8 runs, the flake rates now 3 of 4 (75%) and 2 of 4 (50%), the rerun on top.
