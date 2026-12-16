# interop-harness on AWS (milestone 4 plan)

The harness's `peermatrix` binary on a self-terminating spot instance.

Status, Dec 15 2026: **planned and written, not applied.** Nothing in any AWS account was
touched, no credentials were used, and nothing was pushed to GitHub. Running it waits for
Yash's go-ahead.

## Layout

```
GitHub PR ──► GitHub-hosted runner (free) ──► peermatrix plan/build/run ──► GHCR images (free, public)
                                                    (github-pr-lane.example.yml, not pushed)

EventBridge Scheduler (off until enable_schedules = true)
   daily 02:00 UTC  ─┐
   weekly Sun 03:00 ─┼─► ec2:RunInstances(launch template, tag peermatrix-lane=<lane>)
   by hand (trial)  ─┘          │
                                ▼
          spot c6a.2xlarge, Ubuntu 24.04, default VPC, no inbound ports
          bootstrap.sh: docker + peermatrix + yq ─► peermatrix plan ─► peermatrix build ─► peermatrix run
                │ pull/push images by fingerprint        │ results + run log
                ▼                                        ▼
          ECR private  peermatrix/<impl-id>             S3 peermatrix-results-<acct>-<region>
          ECR pull-through  public.ecr.aws (redis)     results/, state/last-commit, state/results.jsonl
                                │
          powers itself off when done (and after max_run_minutes at the latest) ─► terminated
```

What stays when nothing runs: the ECR images, the S3 bucket, and the schedules. No
instance, no NAT gateway, no load balancer, no always-on box.

Lanes (instance tag `peermatrix-lane`):

| Lane | What it runs | When |
|---|---|---|
| `change` | pairs touching images changed since the last completed run (`state/last-commit`); falls back to `full` when there is no base | daily |
| `full` | every test not in the failing list | weekly |
| `browser` | chromium/firefox/webkit-js-v3.x against the latest peer of each family | by hand |
| `trial` | cold fill of all images, `full` with peermatrix, `browser`, then unified's own `run.sh` on the same machine for comparison | once, by hand |

## Files

| File | What |
|---|---|
| `versions.tf`, `variables.tf`, `main.tf`, `outputs.tf` | the whole setup (20 resources, 9 lookups) |
| `bootstrap.sh.tftpl` | the runner's user-data: tools, logins, lane, upload, power-off |
| `impl_ids.auto.tfvars`, `gen-impl-ids.sh` | one ECR repo per image id (50 at unified-testing 2bcb554) |
| `terraform.tfvars.example` | the values to fill in; no secrets |
| `deploy-policy.json` | least-privilege IAM policy for whoever applies it (replace ACCOUNT_ID and REGION) |
| `github-pr-lane.example.yml` | sketch of the PR lane on GitHub-hosted runners (not pushed) |

## What was checked in the sandbox, and what was not

- Every `.tf` file and the tfvars parse as HCL (python-hcl2); every `var.`, `local.`,
  resource and data reference resolves; all 50 repo names are valid ECR names.
- `bootstrap.sh.tftpl` renders with sample values and passes `bash -n`.
- `deploy-policy.json` is valid JSON, 22 statements, 5.5 k characters (limit 6,144).
- **Not run:** `terraform init/validate/plan`. Running the Terraform binary in the sandbox
  was not allowed, and `plan` needs AWS credentials anyway. The first `terraform plan` on
  Yash's side is the real validation; expect small fixes there.
- **Not tested on AWS:** spot capacity, the bootstrap end to end, the deploy policy's
  completeness (it is tight on purpose; a missing permission shows up as an AccessDenied
  naming the action).

## Cost (us-east-1, prices read Dec 15 2026; spot prices move daily)

Prices: c6a.2xlarge on-demand $0.306/h, spot about $0.13–0.14/h; ECR storage $0.10/GB-month;
ECR to EC2 in the same region and S3 in the same region: no transfer charge; gp3 $0.08/GB-month;
public IPv4 $0.005/h.

Monthly, once schedules are on:

| Item | Assumption | $/month |
|---|---|---|
| Runner, daily change lane | ~25 min × 30 | ~1.8 |
| Runner, weekly full lane | ~60 min × 4.3 | ~0.6 |
| Disk + public IP while running | ~17 h | ~0.3 |
| ECR storage | 40–60 GB of images (3 fingerprints kept per image) | 4–6 |
| S3 results + state | well under 5 GB | < 0.2 |
| Scheduler, budget, pull-through rule | free tiers / no charge | 0 |
| Docker Hub token in Secrets Manager (optional) | 1 secret | 0.4 |
| **Total** | | **~$7–10** |

Upstream's runners today are self-hosted always-on x64 machines of unknown size; the Dec 14
estimate assumed ~$125/month for one always-on box, which is not a measured number.

First trial run (one instance, hard stop at 4 h):

| Item | $ |
|---|---|
| c6a.2xlarge spot, ≤ 4 h | ≤ 0.6 (on-demand fallback ≤ 1.3) |
| 100 GB gp3 + IPv4 for 4 h | ~0.06 |
| ECR storage for the filled images, if destroyed within a week | ~1 |
| **Trial total** | **about $1–2**, under $5 even if left up for the month |

## Access needed

**Recommended: Yash applies it himself.** He runs `terraform apply` from his own machine or
AWS CloudShell with the credentials he already uses (SSO or his admin user). Nothing is handed
to Claude. He shares back the run results (the `summary.md` files or a listing of the bucket),
or nothing at all.

If he would rather apply with a narrower identity, `deploy-policy.json` is the most it needs:

- create/delete only `peermatrix-*` roles, the `peermatrix-runner` instance profile, `peermatrix/*` ECR repos,
  the `peermatrix-results-*` bucket, `peermatrix-*` schedules and budgets;
- attach only `AmazonSSMManagedInstanceCore`, pass only `peermatrix-runner` (to EC2) and
  `peermatrix-scheduler` (to EventBridge Scheduler);
- change, delete or terminate only EC2 things tagged `project=peermatrix-interop`; tag EC2 things
  only while creating them;
- start a runner only with the `project=peermatrix-interop` tag and from a launch template;
- open a Session Manager shell only on runners tagged `project=peermatrix-interop`;
- one-time creation of the spot service-linked role.

What runs afterwards uses no long-lived keys at all: the runner uses its instance role
(ECR push/pull on `peermatrix/*`, S3 read on `bin/`, read/write on `results/` and `state/`), and
the scheduler uses its own role (start one runner from this template, nothing else).

**Handover rules.** Keys are never pasted into chat. If Claude should ever apply or operate
it, the safe route is a separate identity with only `deploy-policy.json`, created by Yash,
used for the trial and deleted afterwards, with its credentials stored in the environment's
secret settings rather than a message. The recommended route needs none of that.

Note: this sandbox's environment already contains AWS access key variables. They were not
used for any of this work and will not be.

## Steps for the trial (for Yash)

1. Build the binaries once: `cargo build --release` (linux x86_64) → `dist/peermatrix`; put
   mikefarah yq v4 (linux amd64) at `dist/yq`.
2. `cp terraform.tfvars.example terraform.tfvars`, fill in `budget_email`.
3. Optional: in Billing → Cost allocation tags, activate `project` so the budget counts
   peermatrix's spend (it shows $0 until then).
4. Optional: create a read-only Docker Hub token, store it as a Secrets Manager secret
   `{"username":"…","token":"…"}`, set `dockerhub_secret_arn`. A cold fill pulls many base
   images, and Docker Hub allows 100 anonymous pulls per 6 h per IP.
5. `terraform init && terraform plan` → check → `terraform apply`.
6. Run the `start_trial_command` output. Watch with `results_command`; results land under
   `s3://<bucket>/results/<time>-trial-<instance>/`.
7. `terraform destroy` when done (default settings delete images and results with it).

## Browsers on AWS

The sandbox could not build browser images: their Dockerfiles run
`npx playwright-core install --with-deps`, and Playwright's download servers do not resolve
there. On AWS the runner has ordinary internet, so `peermatrix build` builds
chromium/firefox/webkit-js-v3.x like any other image and pushes them to ECR; later runs pull
them by fingerprint.

The `browser` lane (part of the trial) runs each browser image against the latest peer of
every family (js-v3.x, go-v0.52, rust-v0.56, …), and the trial's unified `run.sh` run covers
the same browser tests, so both verdicts can be compared test by test.

Known risk: unified-testing gives browser containers no extra shared memory, and Docker's
default `/dev/shm` is 64 MB, which can crash Chromium. If the trial shows that, peermatrix needs
a `--shm-size` option for browser images (a small change).
