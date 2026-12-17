# Milestone 7: presets, help overlay, README walkthrough, recorded demo

Done when (from the plan): the README matches the TUI.

## How "matches" is checked

- The keys table in the top-level README sits between `<!-- keys:start -->` and
  `<!-- keys:end -->` and is generated from `crates/peermatrix/src/tui/keymap.rs`, the list the
  footer and `?` also read. The test `readme_keys_match_the_tui` fails when they differ;
  `UPDATE_SNAPSHOTS=1 cargo test -p peermatrix` rewrites the section.
- The walkthrough ("A first session") quotes screens from `pty/`, captured from the release
  binary in a real terminal (pty, 140 x 36) during the recorded demo below.

## The demo

`demo.cast` is an asciicast v2 recording (89 s, 140 x 36), made by `record.py` from the keys
in `steps.json`. Play it locally with `asciinema play demo.cast`. It has not been uploaded
anywhere.

Sandbox, Docker in a 2 vCPU / 8 GB cgroup (the medium instance size); the TUI itself ran
outside that cgroup, so Home shows the host's 4 CPUs and 13.7 GB, and `--workers 2` set the
worker count. `ut-fault` is the unified-testing copy from milestone 6, with `faulty-go`
(go-v0.52 wrapped in a failure-injecting script, back on `fault-v1.sh`). The result store was a
copy of milestone 6's (7 runs), so History has a past.

```sh
peermatrix tui --repo ut-fault --store demo-store.jsonl --out m7/run --timeout 10 \
  --workers 2 --presets m7/presets.yaml
```

| Step | Keys | Screen file |
|---|---|---|
| Home, then the presets list: only the two built-ins; `latest` is the starting pick | `p`, `Esc` | `00-start`, `01-home-presets` |
| Implementations shows 268 tests, "preset latest" | `2` | `03-impls-latest` |
| None, then go-v0.52 and faulty-go; transports quic-v1, tcp, ws: 20 tests | `n`, arrows, `Space`, `Tab` | `06-impls-two`, `07-impls-transports` |
| Save the pick as `faulty-smoke` | `s`, typing, `Enter` | `08-save-prompt`, `09-saved` |
| The list now has faulty-smoke, marked as the current pick | `p`, `Esc` | `10-presets-list` |
| Run: 20 tests in 36 s, fail 3, timeout 2, pass 15 | `Enter` | `12-run-start`, `13-run-going`, `14-run-done` |
| Failures, worst first, with both logs | `6`, `↓` | `15-failures`, `16-failures-next` |
| History: 2 flaky quic-v1 tests, ws + tls "broke since 12-17 08:04, the faulty-go image changed" (the script went back from v2 to v1), 2 failing | `7` | `17-history` |
| Help: this screen's keys, the global keys, what each screen is for | `?` | `18-help` |

The 20 tests are 2 fewer than milestone 6's 22: there `--transport-select 'tcp|ws|quic-v1'`
also matched `wss` (a substring), while the preset matches transport names exactly.

## Presets from the command line

`presets-cli.txt`: `peermatrix presets` lists the built-ins and the saved `faulty-smoke`
(20 tests); `run --preset faulty-smoke --list-tests` gives the same 20 tests the TUI ran; adding
`--transport-select tcp` narrows it to 8. `presets.json` is `peermatrix presets --json`
(schema `peermatrix/presets/v1`), `presets.yaml` the file the TUI wrote.

## Tests

`cargo test`: 17 TUI tests (3 new: save, load and remove a preset; a preset with ids gone from
images.yaml and an unreadable file; the README keys), 10 core tests (1 new). New snapshots:
`2-save-preset`, `presets-list`; `help-home` now has the Screens section.
