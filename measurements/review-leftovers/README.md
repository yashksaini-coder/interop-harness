# Review leftovers (Dec 18, 2026)

Checks for the 10 items left from the PR #9 review.

- `stopped-run/`: TUI on the ut-fault repo, `R` (rerun 11 tests, 1 worker), `q` after 4 s.
  results.json then holds 2 pass, 2 infra and 7 not-run (before this change the 7 were
  missing). No test containers were left behind.
- `parity-bang.txt`, `cases-bang.txt`: `!pat` in the test filters lists the same tests as
  unified-testing in all 5 cases.
