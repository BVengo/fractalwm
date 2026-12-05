# Development

Use stable Rust with the `rustfmt` and `clippy` components installed.
With rustup:

```sh
rustup component add rustfmt clippy
```

## Git hooks

Enable the versioned hooks once per clone:

```sh
git config --local core.hooksPath .githooks
```

The pre-commit hook runs `cargo fmt --all`. If Rust files have unstaged
changes afterward, it stops the commit so you can review and stage them.
Rust files must be fully staged; the hook never stages changes automatically.

## Checks

```sh
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features --locked -- -D warnings
cargo test --workspace --all-features --locked
```

GitHub Actions runs these checks on pushes and pull requests.

## Runtime smoke test

The optional runtime test needs Python 3.11+, Xvfb (`xvfb-run`), `xdotool`, Alacritty,
libX11, and Mesa software rendering. It starts its own X server and private Wayland
runtime directory, leaving the current desktop untouched:

```sh
cargo build --locked
xvfb-run -a python3 tests/runtime_smoke.py
```

Failures print compositor logs and relevant application events.

To save screenshots for visual review, add `--screenshots /tmp/fractalwm-review`
to the runtime test command (requires ImageMagick `import`).
