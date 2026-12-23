# Contributing

`twice` reruns an evaluation command and checks whether its published task-pass count agrees with
the reruns. It is a checker, not a runner: it executes the command in a bundle and judges the
numbers that come back.

## Set up

Linux, the Rust stable toolchain, `prlimit` from util-linux, and Python 3 for the bundled examples.
The checker itself does not call a model and needs no API key.

```bash
git clone https://github.com/phanindrasai27/twice.git
cd twice
cargo build --locked
```

## Run the tests

```bash
cargo test --locked
```

The six tests in `tests/cli.rs` drive the binary against the three example bundles, which are
synthetic and offline. `./target/debug/twice check examples/stable` and `examples/flaky` are the
fastest way to watch a verdict change.

## What is where

```
src/main.rs   the checker: argument parsing, the rerun loop, the interval, the verdict, the report
tests/cli.rs  the binary's end-to-end tests against examples/
examples/     the stable, flaky and underpowered bundles, each a claim.json plus its command
SPEC.md       the bundle and report format, the limits, the exit codes
BENCHMARK.md  how the three included cases are reproduced
action.yml    the composite action that wraps the checker for CI
```

## What a good pull request looks like

- One concern per pull request, with `cargo test --locked` passing.
- A change to task IDs, exit codes or reported statistics comes with a small invented bundle under
  `examples/` that shows the behaviour. Never a real evaluation.
- A contribution that changes a verdict explains the old and the new result, and adds a test that
  fails with the old behaviour.
- Rerun limits, report format changes and compatibility notes go into `SPEC.md` in the same pull
  request, because that file is what a consumer of the report reads.

## Two things to keep in mind

- **This program runs the command in the bundle.** Review bundle code before executing it, and do not
  point it at a bundle you have not read.
- **No private evaluations and no credentials** in a bundle, an issue, or a pull request.

## Claiming an issue

Comment on the issue with what you plan to do before you start, so two people do not write the same
patch. If your plan changes once you are in the code, say so there.

The code is MIT.
