# twice bundle format, version 1

A bundle is a directory. Regular files and directories are copied into a fresh working
directory for each run. Dotfiles, `target/`, `report.json`, `report.md`, symlinks and
other non-regular entries are skipped. This does not block access to the rest
of the filesystem or the network.

## claim.json

| field | type | required | meaning |
|---|---|---|---|
| name | string | no | label for the report, defaults to "unnamed" |
| command | string | yes | shell command, run with `sh -c` inside the run copy |
| tasks | integer | yes | number of tasks the claim is about |
| claimed | number | yes | the number under test, in task units |
| repeats | integer | no | how many times to run, default 5 |
| timeout_secs | integer | no | CPU cap in seconds, default 300; wall deadline is `timeout_secs + 5`, then the direct child process is killed |
| memory_mb | integer | no | address-space ceiling per run, default 1024 |

## results

The command writes JSONL to the path in `$TWICE_RESULTS`, one object per task:

    {"task": "t01", "pass": true}

`task` must be unique and stable across runs; that is what makes per-task flips visible.
A run must exit successfully and report exactly the declared number of unique tasks. Missing or non-boolean outcomes, duplicate IDs, and changed task sets are errors.

## report.json

| field | meaning |
|---|---|
| schema | 1 |
| bundle_hash | fnv1a64 over every input file's path and contents |
| claim | the fields from claim.json that affect the verdict |
| runs[] | index, passed, total, duration_ms, error |
| tasks[] | task id and its per-run pass values |
| stats | mean, sd, se, ci_low, ci_high, noise_band, pooled, wilson_low, wilson_high, unstable_tasks |
| verdict | reproduced, not-reproduced or underpowered |
| verdict_reason | one sentence |
| report_hash | fnv1a64 over the report minus timestamps, durations and itself |

`report_hash` exists so a report can be checked later: `twice verify` recomputes the verdict
from `tasks[]` and the checksum from the rest, and fails when either disagrees. The non-authenticating checksum is an integrity check for accidental changes.

## verdict rules

1. Failed or malformed runs are errors. Fewer than 3 completed repeats or fewer than 20 tasks gives `underpowered`.
2. If every run produced the same count and it equals the claim, `reproduced`.
3. If the claim sits inside `mean +/- 1.96 * se`, `reproduced`, otherwise `not-reproduced`.

Exit codes: 0 reproduced, 1 not-reproduced, 2 underpowered, 3 usage or error.

## limits of the format

- The claim is a single number in task units. Claims about latency, cost or quality scores are
  out of scope in version 1.
- Task identity is the only pairing key. If a command renames tasks between runs, flips cannot
  be attributed.
