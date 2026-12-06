# Feature architecture

Follow the live development architecture in [CONTRIBUTING.md](CONTRIBUTING.md).

- Put new behavior and feature decisions in `crates/fractal-core`, exposed through
  the reloadable `fractal-policy` process. Prefer typed `desktop::Query` operations
  for non-layout decisions. This is the default for future features as well.
- Keep `src/` responsible for resource ownership, input/protocol adapters, and
  applying validated decisions. Keep persistent feature state in host snapshots
  so worker replacement, failure, and rollback preserve it.
- Extend existing host operations before adding a host-only implementation. If a
  feature needs new Wayland/GPU/device plumbing or an incompatible schema, explain
  that one-time host upgrade; keep subsequent behavior edits reloadable.
- Keep any new reloadable feature crates under `crates/`, so the watcher and
  non-host workspace test gate include them automatically.
- Add core tests and result validation for new queries. Extend the live reload
  smoke test for new behavior domains and verify existing applications survive.
- Never automatically restart the host when a behavior build/reload fails.

Checks: `cargo fmt --all -- --check`,
`cargo clippy --workspace --all-targets --all-features --locked -- -D warnings`,
`cargo test --workspace --all-features --locked`. For live development changes,
also build the workspace and run `xvfb-run -a python3 tests/development_smoke.py`.
