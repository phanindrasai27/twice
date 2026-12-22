# Contributing

Use Linux with the Rust stable toolchain, `prlimit` from util-linux, and Python 3 for the bundled examples. Run `cargo test --locked` before opening a pull request. Include a small invented bundle for changes to task IDs, exit codes, or reported statistics. Do not upload private evaluations or credentials.

Keep rerun limits, report format changes, and compatibility notes in `SPEC.md`. For a contribution that changes a verdict, explain the old and new results and add a test that fails with the old behavior. This program runs the command in the bundle. Review bundle code before executing it.
