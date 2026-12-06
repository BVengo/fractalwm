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

## Live policy development

Use `--dev /absolute/path/to/checkout` with either `--backend native` or
`--backend nested`. The host stays running while the watcher tests all non-host
workspace crates and builds `fractal-policy` in a separate target directory. Saving worker/core
sources triggers a build; Meta+Shift+B (Ctrl+Alt+Shift+B nested) requests another
without restarting. An on-screen status panel shows queued/building/validation
progress, successful reloads, rejected candidates, and rollback. Progress stays
visible until completion; success stays for 4.5 seconds, failures for 12 seconds.
Without `--dev`, the shortcut shows that live rebuild is unavailable. Build/test
failure details are in `target/fractalwm-dev/build.log`. Candidates have unique executable paths, so builds never
overwrite a running worker. Source changes during a build discard that candidate.

### Default architecture for features

Implement new behavior in `crates/fractal-core` and dispatch it through the
replaceable `fractal-policy` worker. This applies to input interpretation,
shortcut policy, command composition, navigation, interactions, visual geometry,
appearance, timing, sizing, and other decisions expressible as data. Keep host additions limited to adapters and
resource operations that genuinely require Smithay/Wayland, GPU, or device objects.
Do not implement new feature decisions directly in a host event handler merely
because the handler is already there.

Layout operations use `src/policy/layout.rs` and `crates/fractal-core/src/protocol.rs`.
New reloadable feature crates belong under `crates/`; that entire tree is watched,
and all non-host workspace crates are tested before promotion. Other behavior uses
typed `desktop::Query` operations in `crates/fractal-core/src/desktop`, called through `src/policy/behavior.rs`. Add a
serializable request, pure implementation, and result contract to the `queries!`
registry. The same implementation supplies the non-development fallback. The
contract compiled into the running host validates replacement results before
application; reject unknown identities, invalid dimensions, non-finite numbers,
and unbounded results as appropriate. Do not validate by requiring equality with
the built-in result: valid changes must be able to change behavior. `ActionPlan`
can compose existing host actions into conditional workflows, and `SwipeEffect`
selects gesture effects without changing host input dispatch.

Keep persistent state in the host as serializable snapshots. Send state with a
query and commit only a validated replacement snapshot. Never keep essential
navigation/gesture state solely in the worker, which may be replaced after any
call. Window handles map to numeric identities; Wayland objects, pointers, Rust
trait objects, and callbacks never cross the boundary. Use existing host operations
for effects. If a new feature needs an additional resource operation or a changed
wire schema, that host upgrade needs a restart once; subsequent compatible
behavior edits must reload. Bump `protocol::VERSION` for incompatible changes.
Do not restart the host as a fallback when a build or worker fails.

Add core tests for each new decision and its result contract so the watcher's test
gate exercises it. For new reload domains, extend `tests/development_smoke.py` to
edit a temporary source copy, prove changed behavior on the running compositor,
and verify existing client PIDs and connections survive. Host plumbing stays
covered by compositor/runtime tests. Pure query results are cached only within a
frame and invalidated on every worker promotion or rollback.

The worker is process-isolated, not a security sandbox for untrusted code.

Run the live-reload integration test after building the workspace:

```sh
cargo build --workspace --locked
xvfb-run -a python3 tests/development_smoke.py
```

It edits a temporary source copy, proves changed layout and shortcut behavior
affects real windows, preserves overview-return state across replacement, tests
the manual rebuild shortcut, rejects compile/test failures, and kills an active
worker to check rollback while preserving the compositor PID and application
processes. Native DRM output, VT release/resume, and physical input need a local hardware session; Xvfb tests
exercise the shared policy and compositor using the nested backend.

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

To run only the active shortcut modal checks (both modifier profiles, input
blocking, and help/launch remapping after reload):

```sh
xvfb-run -a python3 tests/runtime_smoke.py --keybindings-only
```

Native appearance integration can be checked without modifying the current desktop:

```sh
xvfb-run -a python3 tests/appearance_smoke.py
xvfb-run -a python3 tests/session_smoke.py
```

The appearance check needs `gsettings-desktop-schemas`, `xdg-desktop-portal`,
`xdg-desktop-portal-gtk`, and `dbus-run-session`. It uses temporary configuration
and runtime directories on a private D-Bus session and verifies dark/light values
through the public Settings portal. The session check verifies restart and exit
with an isolated nested compositor. Physical VT switching still needs hardware.

Check Alacritty's server-side decoration negotiation with:

```sh
xvfb-run -a python3 tests/decoration_smoke.py
```

This asserts the Wayland decoration configure event selects server-side mode,
then checks session restart and exit. Native cursor scanout still needs a GPU
session; unit tests check theme-size selection, animation data, and the fallback.
