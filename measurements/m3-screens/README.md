# Milestone 3 check: pick and pull on an empty machine (Dec 16, 2026, sandbox, 4 vCPU)

1. The six images (go-v0.50/51/52, rust-v0.56, js-v2.x, js-v3.x) were pushed to a local
   registry:2 on localhost:5000 under `peermatrix/{id}:{fingerprint}`.
2. `doctor.json`: `peermatrix doctor --json` against unified-testing, all checks ok.
3. Every implementation image and cache tag was removed (only redis, alpine, registry and
   the redis proxy stayed), so the machine started with 0 of 50 images.
4. `pty/` holds screens (140x36) from `peermatrix tui` in a real terminal, driven by
   `measurements/remake/tui-drive.py`: home, pick go-v0.52 and rust-v0.56 (`n`, Space),
   images (`c` registry lookup, `s` select what the pick needs, `p` pull), back to the pick
   (now "all ready here"), Enter to run.
   Result: both images pulled in 3 s (220 MB), 28 tests, 28 pass, in about 9 s.
5. `run.jsonl`: the same selection from the command line with `--json`; the stream has the new
   `image_started` event (2), then `image_ready` (2), 28 `test_started`/`test_finished`, exit 0.
6. `parity.txt`: test selection still matches unified-testing's `run.sh --list-tests` on all
   8 flag sets from milestone 1.

The screens were captured before one wording change: the images bar and the run screen
now say "2 pulled" and "2 already here" instead of the core's raw names
("registry-hit", "local-hit"), and the implementations list says "not here" instead of
"missing", to match the images screen.
