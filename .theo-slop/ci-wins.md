# CI execution time

One measurable opportunity in .github/workflows/ci.yml is cross-run Cargo reuse. The check job has no explicit Cargo or Nix cache across runners. Key Cargo registry and target reuse by OS, architecture, Rust toolchain, flake.lock and Cargo.lock. Measure restore and save overhead before enabling.

On this Linux VM the initial cargo test --locked reported 44.01 s to finish the test profile. With unchanged inputs, cargo test --locked --no-run reported 0.12 s. The 43.89 s difference is a local full-hit reference including dependency setup. Actual CI savings are unknown. Clippy runs first and can already warm some artifacts. GitHub queue time and test execution are excluded.

The Nix package build uses a separate release environment. It verifies packaging in addition to the devShell checks. Keep both checks. No forced single job, redundant identical build or explicit source installation of CI tools appears. PR concurrency cancellation and timeout-minutes are absent. Their benefit depends on overlap and hangs, so neither contributes to the estimate.

Both uses entries match release tags in actions.lock. Workflow and lock are unchanged. Nix is unavailable in this VM.
