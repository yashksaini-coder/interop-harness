# Images: build, registry, legacy, browser

Back to the [README](../README.md).

## Building images (milestone 2)

`peermatrix images --plan plan.json --registry <host:port>` (alias `peermatrix build`) (or `--ids a,b,c`) gets each image
the plan needs, in this order:

1. **local**: `peermatrix-cache/<id>:<fingerprint>` is already on this machine;
2. **registry**: pull `<registry>/peermatrix/<id>:<fingerprint>`;
3. **build**: fetch the source (git fetch of the pinned commit, cached under
   `~/.cache/peermatrix/src`), apply the patch, and `docker build` with the same build args
   unified-testing uses; with `--push`, push it to the registry. (In milestone 2 this
   step called unified-testing's `lib/build-single-image.sh`; peermatrix now does it itself.)

Each image is also tagged with the name unified-testing expects
(`transport-implementations-<id>`), so `peermatrix run` and unified's `run.sh` both find it.
The fingerprint covers the `images.yaml` entry and the image's build inputs; browser
images fold in their base image's fingerprint, and bases are built first. `--dry-run`
lists what would be built; images are pushed only with `--push`. A report goes to
`<out>/build-report.json`, build logs to `<out>/logs/`.

In the sandbox the registry is a plain `registry:2` container on `localhost:5000`. Any
registry Docker can push to works the same way, for example GHCR (not tried yet).

### Measured (Dec 15, 2026)

Same host and the same 6 implementations as above. "Fresh" means `docker system prune
-af` first: no images and no Docker build cache, like a new machine. The registry
runs on the same host, so pull times here are best case; pulls from a remote registry will be slower.
Raw files are in `measurements/m2/`.

| Case | Images built | Wall time | Disk on the machine |
| --- | --- | ---: | --- |
| Build all 6 from nothing (peermatrix, includes push) | 6 | 471 s | 6.2 GB images + 11.2 GB build cache |
| Same, unified-testing forced rebuild | 6 | 452 s | 6.2 GB images + 11.2 GB build cache |
| Fresh machine, nothing changed (peermatrix) | 0, 6 pulled | 28 s | 6.2 GB images, no build cache |
| Fresh machine, js-v3.x changed (peermatrix) | 1, 5 pulled | 63 s | 6.2 GB images + 1.8 GB build cache |
| Warm machine, js-v3.x changed (peermatrix) | 1, 5 reused | 48 s | as before |
| Warm machine, js-v3.x changed (unified forced rebuild) | 6, cache hits | 49 s | 6.2 GB images + 12.0 GB build cache |
| `images.yaml` comment-only change (peermatrix) | 0 | plan: 0 tests | - |

The registry held all 6 images (plus two js-v3.x variants) in 1.8 GB, against 6.2 GB
unpacked. The 42 tests of the js-v3.x change lane all passed on the pulled images (97 s).

What this means: on a machine that keeps its Docker build cache, unified-testing's forced
rebuild is already about as fast, because Docker's layer cache does the same job. The
saving is on fresh machines, such as a newcomer's laptop or a CI runner: a js-v3.x
change costs 63 s of image work instead of 452 s, and the machine needs about 8 GB of
disk instead of about 18 GB. `sandbox/ut-force-build.sh` is the wrapper used to time
unified's rebuild without running tests.

## Legacy images (milestone 3)

Older images (rust-v0.53 to v0.55, go-v0.38 to v0.48, jvm, c, zig and others marked
`legacy: true` in `images.yaml`) speak the old contract: lowercase env (`is_dialer`,
`ip`, `redis_addr`, `transport`, `security`, `muxer`) and a fixed Redis key
`listenerAddr`. `peermatrix run` handles them the way unified's `run.sh` does: when either
side is legacy it starts one small `libp2p-redis-proxy` container for that test, which
renames the key to the test's own key, and points the legacy side at it. Nothing in
the images changes.

`peermatrix build` builds the proxy image too when a plan has a legacy image. Its fingerprint
is the content of `lib/redis-proxy`, so it is pulled from the registry like any other
image (1.3 MB).

Upstream's `failing` alias lists every legacy image, so today neither unified's PR and
daily runs nor peermatrix's default expectations run them. To run them anyway, pass an empty
expectations file (`rules: []`, see `measurements/m3/no-expect.yaml`).

### Measured (Dec 15, 2026)

4 vCPU, 4 workers, all images already local. Files in `measurements/m3/`.

| What | unified `run.sh` | peermatrix |
| --- | --- | --- |
| go-v0.45 against go-v0.50..v0.52, rust-v0.56, js-v2.x, js-v3.x (85 tests) | 82 pass, 3 fail, 321 s, 409 CPU core-s | same 82 pass, 3 fail, 70 s, 150 core-s |
| rust-v0.55 against the same peers (82 tests) | 82 pass, 324 s, 414 core-s | 82 pass, 60 s, 172 core-s |
| go-v0.45 and rust-v0.55 against each other (31 tests) | not run | 31 pass, 13 s |

The 3 failures are the same in both runners: go-v0.50, v0.51 and v0.52 dialers cannot
connect to a go-v0.45 WebTransport listener (the other direction passes). Builds:
go-v0.45 34 s, rust-v0.55 285 s, proxy 33 s. peermatrix's peak memory was higher
(2.8 GB against 1.7 to 2.0 GB) because it keeps more containers running at once.

## Browser images

Not measured. All three js-v3.x browser builds (chromium, firefox, webkit) stopped at
`playwright-core install --with-deps`: Ubuntu packages installed, but the Playwright
browser download servers (`cdn.playwright.dev` and its Microsoft mirror) do not resolve
from this sandbox. Error lines are in `measurements/m3/build-logs/`. peermatrix builds and
runs browser images with the same Dockerfiles and the same `docker run` path as other
images, so they should work on a machine with normal internet, but that is not checked.
`chromium-rust-*` images were not tried; they are in the `failing` alias too.
