# Changelog

## 0.1.0 release candidate

- Compare a claimed count against reruns of a trusted command and record per-task flips.
- Reject incomplete runs, duplicate task IDs, and ID sets that change across runs.
- Add offline CLI tests and a Linux CI job.
- Pass composite-action inputs as data rather than shell source.
