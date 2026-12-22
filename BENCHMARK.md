# Offline checker benchmark

Three synthetic bundles ship with the repository. They require no API key and do not establish how often published evaluations reproduce.

| Bundle | Expected result | Evidence from the checker |
| --- | --- | --- |
| `examples/stable` | Exit 0, reproduced | All five reruns got 14 of 20. |
| `examples/flaky` | Exit 1, not reproduced | The bundle claimed 16 of 20. Five seeded reruns averaged 11.00; the normal-approximation interval was 9.93 to 12.07. |
| `examples/underpowered` | Exit 2, underpowered | Two repeats completed, below the checker's minimum of three. |

JSON reports are in [`evidence/`](evidence/). Re-run each bundle with `cargo build --locked` and `./target/debug/twice check examples/<name> --json`. To check the saved verdict and checksum, use `./target/debug/twice verify evidence/<name>.json`. Times and report dates can differ on another machine.

Excluded: earlier external artifact checks required upstream datasets not bundled here, and their separate full-table pass was not a `twice` run. Neither is counted in this benchmark.
