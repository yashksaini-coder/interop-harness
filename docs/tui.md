# The TUI

Back to the [README](../README.md).

Number keys switch screens, `Esc` goes back, `?` lists every key and what each screen is
for, `q` quits. The footer shows the keys for the screen you are on.
[A first session](#a-first-session) walks through it with screens from a real terminal.

| # | Screen | What it shows |
|---|---|---|
| `1` | Home | This machine (CPUs, memory, workers, Docker, free disk), how many images are here, the last run, and the doctor checks. |
| `2` | Implementations | Four lists: implementations (grouped by family), transports, secure channels, muxers. The header shows the test count, a time estimate (from your last run, or the sandbox figure of 5.3 s per test per worker), how many images must be fetched first, and the preset the pick matches. The bottom line is the same selection as a `peermatrix run` command line for CI. |
| `3` | Images | Every image: here, out of date or not here, its fingerprint, size, and whether the registry has it. A bar shows each pull or build as it happens (local, then registry, then build). |
| `4` | Matrix | A dialer × listener grid for one transport, rows and columns numbered in `images.yaml` order. Each cell is the newest verdict of that pair's tests from the result store: `✓` pass, `◐` every result so far passed but some of the pair's tests have not run, `~` flaky, `✗` fail, `-` expected to fail, `·` not run yet, `k` only known-failing tests (skipped), blank when the pair shares no test on that transport. Dimmed cells ran on images that have changed since. The side pane lists the cell's tests with verdict, time and the last 5 runs. |
| `5` | Live run | Progress with time left (from the pace so far, or from your last run before every worker has finished a test), verdict counts, CPU and memory gauges, what each worker is running and for how long, the queue, and every test as its verdict lands. Stopping lets tests already started finish first. |
| `6` | Failures | The tests of the current run, or of the last saved run (`results.json` in `--out`) when nothing has run yet, worst first. For the selected test: the pair, transport, verdict and failed phase, both image ids, whether a rule expects it to fail, a repro command, each attempt's outcome, phase, exit codes, times and Redis key, and the dialer and listener logs side by side. Marking a test adds a known-fail rule to the expectations file (and takes out a rule it added). |
| `7` | History | Every test in the result store with its status across past runs: `flaky` (mixed results on the same images, with the share of runs that failed or passed only on a retry), `broke` and `fixed` (the result flipped, with the image change that came with it, e.g. "since 12-16 18:32, the faulty-go image changed (dialer)"), `failing`, `passing` or `expected` (known-fail). Results saved before image fingerprints were kept (before milestone 4) are compared only with each other, and a flip next to one says the images are unknown. Each row has a trail of the last 12 results (`✓` pass, `~` passed on a retry, `✗` fail, `t` timeout, `!` infra, `-` expected or unsupported). For the selected test: every run, newest first, with both image fingerprints and `← image changed` where one changed. |

## Keys

Generated from `crates/peermatrix/src/tui/keymap.rs`, the same list the footer and `?` show;
a test fails if this table and the TUI differ.

<!-- keys:start -->
| Screen | Keys |
|---|---|
| Everywhere | `1-7` go to a screen · `:` command palette: type to find any action · `?` all keys · `Esc` back · `q` quit · `Ctrl-C` quit now |
| `1` Home | `Enter` pick implementations · `p` load a preset · `R` rerun the last run's tests · `d` check this machine again |
| `2` Implementations | `Space` toggle (on a family: all of it) · `Enter` run · `i` get the images this needs · `s` save this pick as a preset · `p` load a preset · `Tab` next list · `h` only images ready here · `l` latest of each family · `a` / `n` all / none · `f` known-failing tests on/off · `↑↓ PgUp PgDn` move |
| `3` Images | `Space` select · `p` get selected · `s` select what the pick needs · `m` / `n` select all missing / none · `b` build selected from source · `x` remove selected from this machine · `c` look up in the registry · `r` rescan · `↑↓ PgUp PgDn` move |
| `4` Matrix | `Enter` run the marked cells, or this one · `Space` mark a cell · `t` / `T` next / previous transport · `r` / `c` run this row / column · `a` all implementations / the pick · `f` known-failing tests on/off · `n` clear marks · `←↑↓→ hjkl` move |
| `5` Live run | `↑↓` move · `x` next failure · `Enter` details and logs · `f` rerun the failed tests · `F` follow · `q` stop the run / back |
| `6` Failures | `↑↓` next / previous test · `r` rerun this test · `c` copy a repro command · `m` mark expected to fail (press twice) · `R` rerun every failed test · `Tab` next attempt · `PgUp PgDn J K` scroll the logs · `g` / `G` logs top / end · `v` needs a look / did not pass / all |
| `7` History | `↑↓ PgUp PgDn` pick a test · `r` rerun it · `R` rerun all shown · `v` filter |
| Presets list (`p`) | `↑↓` move · `Enter` load the preset into screen 2 · `x` remove it (press twice) · `Esc` / `p` close |
| Command palette (`:`) | `letters` filter · `↑↓ PgUp PgDn` move · `Enter` do it · `Esc` close |
<!-- keys:end -->

## Command palette

`:` on any screen, the live run included, opens a box that lists every action of every
screen (all but the moving keys), the screens themselves and the saved presets. Type a few
words in any order (`rescan`, `matrix row`, `preset tcp`) and press Enter: it goes to that
screen and presses that action's key, so it does what the key does there. On the right is
the key, with the screen's number in front when it is another screen's. This screen's actions
are listed first, and Enter does nothing until you type or move, so `:` Enter can't start a
run. Esc closes it.

- Actions on the row or cell under a screen's cursor say so ("rerun the highlighted test").
  They use that screen's cursor as you left it, which the palette doesn't show.
- Get, build and remove on the Images screen need images selected when used from another
  screen; otherwise the palette goes there and asks you to select them.
- On the live run, the palette's Back leaves the screen without stopping the run, and Quit
  stops the run and quits.

## Presets

A preset is a saved pick from screen 2: exact implementation ids, transports, secure
channels, muxers, and whether known-failing tests are included. `s` on screen 2 saves the
current pick under a name (letters, digits, `-`, `_`, `.`); `p` on Home or screen 2 lists the
presets, `Enter` loads one into screen 2, `x` twice removes it. Two are built in and follow
`images.yaml` as versions are added: `latest` (newest version of each family, every
transport; the pick the TUI starts with) and `latest-tcp` (the same on tcp only, a quick
smoke check).

Saved presets are one YAML file: `$PEERMATRIX_PRESETS`, else
`$XDG_CONFIG_HOME/peermatrix/presets.yaml`, else `~/.config/peermatrix/presets.yaml`
(`--presets FILE` picks another). It can be checked into a repository for CI:

```yaml
presets:
- name: faulty-smoke
  ids: [faulty-go, go-v0.52]
  transports: [tcp, ws]       # empty or left out = every transport
  secure: []                  # every secure channel
  muxers: []                  # every muxer
  include_failing: false      # skip the `failing` alias, as the TUI does by default
```

```sh
peermatrix presets                         # every preset, its test count, and ids no longer in images.yaml
peermatrix presets --json                  # same, schema peermatrix/presets/v1
peermatrix run --preset latest-tcp -y      # run one; other filters still narrow it
```

Names in a preset are matched exactly, unlike `--transport-select`, where `ws` also matches
`wss`. Ids that `images.yaml` no longer has are skipped with a warning on the command line and
named when the preset is loaded in the TUI.

## A first session

What a first session looks like, in the order of the recorded demo
(`measurements/m7/demo.cast`, 89 s; `asciinema play` it locally). The screens below are
excerpts of `measurements/m7/pty/`, taken from a real terminal at 140 x 36 with Docker capped
to 2 vCPU / 8 GB.

1. **Start.** `peermatrix` opens on Home: this machine, how many images are already here, the
   last run (none yet) and the doctor checks. `p` lists the presets; on a new machine only the
   two built-ins are there, and `latest` is marked as the current pick.

2. **Pick.** `2` opens Implementations. The header always says what the pick costs:

   ```
    268 tests   about 11m 50s on 2 workers  (5.3 s per test per worker, sandbox measurement)   preset latest
    13 images needed, 9 to get first (i)   known-failing skipped (f)
   ```

   `n` clears the implementations, `Space` ticks go-v0.52 and faulty-go, `Tab` moves to the
   transports, where `n` and `Space` leave quic-v1, tcp and ws: 20 tests, both images already
   here. The bottom line is the same pick as a command line.

3. **Save it.** `s` asks for a name in the footer; `Enter` writes it to the presets file:

   ```
   Save this pick as: faulty-smoke█  Enter saves · Esc cancels · letters, digits, - _ .
   Saved preset faulty-smoke (20 tests) in /tmp/pm/m7/presets.yaml. CI: peermatrix run --preset faulty-smoke
   ```

   (The demo passed `--presets /tmp/pm/m7/presets.yaml`; without it the file is
   `~/.config/peermatrix/presets.yaml`.)

   From now on the header says `preset faulty-smoke`, and the bottom line becomes
   `peermatrix run --preset faulty-smoke`. Next time, `p` then `Enter` brings the pick back.

4. **Get images.** If the header says some images are still to get, `i` fetches them (local,
   then the registry, then a build) and shows each on screen 3. Here both were already here.

5. **Run.** `Enter` starts the run on screen 5: progress and time left, verdict counts, CPU and
   memory, what each worker is doing, and every test as it lands. This one took 36 s:

   ```
    fail 3  pass 15  timeout 2   images: 2 already here
   ```

6. **Failures.** `6` lists the 5 tests that need a look, worst first. For each: where it
   failed (`in dial+handshake`, `in listen`), every attempt, both image ids, a repro command
   (`c` copies it) and the dialer and listener logs side by side. `r` reruns one test,
   `R` all of them, `m` twice marks one as expected to fail.

7. **History.** `7` reads every past run in the result store. With earlier runs there, it
   showed two flaky quic-v1 tests (60% and 20% of runs on the same images), two ws + tls tests
   that broke "since 12-17 08:04, the faulty-go image changed", and two that fail every run.
   `v` then `R` reruns only the flaky ones.

8. **Help.** `?` on any screen lists that screen's keys, the global keys and what each screen
   is for. Any key closes it; `q` quits.

## Result store

Every run, from the TUI or `peermatrix run`, appends one line per test to the result store:
`$PEERMATRIX_STORE`, else `$XDG_STATE_HOME/peermatrix/results.jsonl`, else
`~/.local/state/peermatrix/results.jsonl` (`--store FILE` picks another, `--no-store` saves
nothing). Each line has the test, its verdict and failed phase, every attempt's outcome and
time, and both image fingerprints, so the matrix can tell a result taken on today's images from
one taken on older ones. Nothing is overwritten; lines written by milestones 1-3 still read.
Only `peermatrix plan --store` uses it to skip tests; `run` never skips because of it.

Only one long job (a run, a pull, a build or a removal) runs at a time. Screen snapshots are
tested in `crates/peermatrix/src/tui/snapshots/` (`UPDATE_SNAPSHOTS=1 cargo test` rewrites them).
Screens from a real terminal are in `measurements/m3-screens/pty/` (home, pick, images on an
empty machine), `measurements/m4/pty/` (matrix and live run at 2 vCPU / 8 GB) and
`measurements/m5/pty/` (Failures screen with injected failures), `measurements/m6/pty/`
(History screen over 7 runs with an image change, then a rerun of the flaky tests) and
`measurements/m7/pty/` (the first session above: presets, a run, failures, history, help).
