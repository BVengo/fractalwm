#!/usr/bin/env python3
"""Test live policy replacement and failure recovery with real Wayland clients in Xvfb.

Only a temporary source checkout is edited. Run after cargo build --workspace --locked:
    xvfb-run -a python3 tests/development_smoke.py
"""
import json
import os
from pathlib import Path
import re
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time

from runtime_smoke import ROOT, run, wait_until


def main():
    binary = ROOT / "target/debug/fractalwm"
    with tempfile.TemporaryDirectory(prefix="fractalwm-development-") as temporary:
        directory = Path(temporary)
        checkout = directory / "source"
        checkout.mkdir()
        for name in ["Cargo.toml", "Cargo.lock"]:
            shutil.copy2(ROOT / name, checkout / name)
        shutil.copytree(ROOT / "crates", checkout / "crates")
        # Cargo needs the host target to exist when resolving the workspace.
        (checkout / "src").symlink_to(ROOT / "src", target_is_directory=True)
        runtime = directory / "runtime"
        runtime.mkdir(mode=0o700)
        wrapper = directory / "client.sh"
        wrapper.write_text(f"#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(ROOT / 'tests/runtime_smoke.py'))} --client\n")
        wrapper.chmod(0o700)
        environment = os.environ.copy()
        for key in ["WAYLAND_DISPLAY", "WAYLAND_SOCKET", "WAYLAND_DEBUG"]:
            environment.pop(key, None)
        environment.update(XDG_RUNTIME_DIR=str(runtime), FRACTAL_SMOKE_DIR=str(runtime),
                           LIBGL_ALWAYS_SOFTWARE="1", RUST_LOG="fractalwm=debug,warn")
        log_path = directory / "compositor.log"
        with log_path.open("w") as log:
            process = subprocess.Popen([str(binary), "--backend", "nested", "--dev", str(checkout),
                                        "--config", str(ROOT / "config.nested.toml"), "--command", str(wrapper)],
                                       env=environment, stdout=log, stderr=subprocess.STDOUT, start_new_session=True)
            try:
                def logs():
                    if process.poll() is not None:
                        raise RuntimeError("compositor exited")
                    return re.sub(r"\x1b\[[0-9;]*m", "", log_path.read_text())

                def window_id():
                    result = subprocess.run(["xdotool", "search", "--name", "FractalWM"], capture_output=True, text=True)
                    return result.stdout.splitlines()[0] if result.stdout else None

                window = wait_until(window_id, "nested compositor")
                run("xdotool", "windowsize", window, "600", "440")
                run("xdotool", "windowfocus", window)

                def key(shortcut):
                    run("xdotool", "key", "--clearmodifiers", "--window", window, shortcut)
                    time.sleep(0.2)

                def corner_pixel(offset=16):
                    # The first tile starts at the default 16px output margin.
                    return subprocess.check_output(["import", "-window", window, "-crop",
                                                    f"1x1+{offset}+{offset}", "-depth", "8", "rgb:-"])

                def notice_is(color):
                    pixel = subprocess.check_output(["import", "-window", window, "-crop",
                                                     "1x1+29+400", "-depth", "8", "rgb:-"])
                    return len(pixel) == 3 and all(abs(actual - expected) <= 1
                                                  for actual, expected in zip(pixel, color))

                def pids():
                    path = runtime / "launch-order"
                    return [int(value) for value in path.read_text().splitlines()] if path.exists() else []

                def alive(expected):
                    assert process.poll() is None
                    assert pids()[:len(expected)] == expected
                    for pid in expected:
                        os.kill(pid, 0)

                def client_size(index):
                    path = runtime / f"client-{index}.log"
                    if not path.exists():
                        return None
                    matches = re.findall(r"Resized\(PhysicalSize \{ width: (\d+), height: (\d+) \}\)", path.read_text(errors="replace"))
                    return tuple(map(int, matches[-1])) if matches else None

                wait_until(lambda: "Policy reloaded" in logs(), "initial policy promotion", timeout=120)
                wait_until(lambda: client_size(0), "initial application")
                wait_until(lambda: corner_pixel() == bytes([26, 26, 26])
                           and corner_pixel(18) == bytes([26, 26, 26]), "rounded frame and client expose desktop")
                key("ctrl+alt+Return")
                wait_until(lambda: len(pids()) == 2 and client_size(1), "second application")
                original_pids = pids()
                before = client_size(1)
                assert before[1] > before[0], before
                protocol = checkout / "crates/fractal-core/src/protocol.rs"
                original = protocol.read_text()
                modified = original.replace("request.layout.insert(window, target.as_ref(), direction)",
                                            "request.layout.insert(window, target.as_ref(), { let _ = direction; SplitDirection::Below })")
                assert modified != original
                count = logs().count("Policy reloaded")
                protocol.write_text(modified)
                wait_until(lambda: logs().count("Policy reloaded") > count, "changed policy promotion", timeout=120)
                alive(original_pids)
                key("ctrl+alt+Return")
                wait_until(lambda: len(pids()) == 3 and client_size(2), "application under changed policy")
                after = client_size(2)
                assert after[0] > after[1], (before, after)
                all_pids = pids()

                # Preserve a non-overview return view across a desktop behavior reload.
                key("ctrl+alt+Home")
                wait_until(lambda: re.findall(r"View changed.*panels=(\d+)", logs())[-1:] == ["1"], "framed view")
                key("ctrl+alt+space")
                wait_until(lambda: re.findall(r"View changed.*panels=(\d+)", logs())[-1:] == ["0"], "overview")
                shortcuts = checkout / "crates/fractal-core/src/desktop/shortcuts.rs"
                original_shortcuts = shortcuts.read_text()
                changed_shortcuts = original_shortcuts.replace('("launch", Action::Launch, "Ctrl+Alt+Return")',
                                                               '("launch", Action::Launch, "Ctrl+Alt+T")')
                assert changed_shortcuts != original_shortcuts
                appearance = checkout / "crates/fractal-core/src/desktop/appearance.rs"
                original_appearance = appearance.read_text()
                changed_appearance = original_appearance.replace("background: [0.1, 0.1, 0.1, 1.0]", "background: [0.12, 0.12, 0.12, 1.0]").replace("corner_radius: 12", "corner_radius: 0")
                assert changed_appearance != original_appearance
                feedback = checkout / "crates/fractal-core/src/desktop/feedback.rs"
                original_feedback = feedback.read_text()
                changed_feedback = original_feedback.replace("[0.35, 0.85, 0.55, 1.0]", "[0.75, 0.65, 0.25, 1.0]")
                assert changed_feedback != original_feedback
                count = logs().count("Policy reloaded")
                feedback.write_text(changed_feedback)
                shortcuts.write_text(changed_shortcuts)
                appearance.write_text(changed_appearance)
                wait_until(lambda: logs().count("Policy reloaded") > count, "desktop shortcuts reloaded", timeout=120)
                alive(all_pids)
                wait_until(lambda: notice_is((191, 166, 64)), "live feedback appearance applied")
                wait_until(lambda: "Appearance updated from live behavior" in logs(), "live appearance defaults applied")
                key("ctrl+alt+space")
                wait_until(lambda: re.findall(r"View changed.*panels=(\d+)", logs())[-1:] == ["1"], "overview return survived reload")
                wait_until(lambda: corner_pixel() != bytes([31, 31, 31])
                           and corner_pixel(18) != bytes([31, 31, 31]), "live square corner paints border and client")
                key("ctrl+alt+Return")
                assert pids() == all_pids, "old default launch binding still active"
                key("ctrl+alt+t")
                wait_until(lambda: len(pids()) == len(all_pids) + 1 and client_size(len(all_pids)), "new live shortcut launches application")
                all_pids = pids()
                count = logs().count("Policy reloaded")
                shortcuts.write_text(original_shortcuts)
                appearance.write_text(original_appearance)
                feedback.write_text(original_feedback)
                wait_until(lambda: logs().count("Policy reloaded") > count, "shortcut defaults restored", timeout=120)
                alive(all_pids)

                wait_until(lambda: corner_pixel() == bytes([26, 26, 26])
                           and corner_pixel(18) == bytes([26, 26, 26]), "rounded frame and client restored")

                # The dev build shortcut explicitly rebuilds unchanged behavior,
                # without exec/restart or new application connections.
                count = logs().count("Policy reloaded")
                key("ctrl+alt+shift+b")
                wait_until(lambda: notice_is((92, 176, 242)), "visible rebuild progress")
                wait_until(lambda: logs().count("Policy reloaded") > count, "manual behavior rebuild", timeout=120)
                alive(all_pids)
                wait_until(lambda: notice_is((89, 217, 140)), "visible rebuild success")
                wait_until(lambda: not notice_is((89, 217, 140)), "success indicator expires", timeout=8)

                # Invalid Rust must leave the worker and all clients running.
                count = logs().count("Policy reloaded")
                protocol.write_text(modified + "\nthis does not compile\n")
                wait_until(lambda: "Policy reload skipped" in logs(), "compile failure rejection", timeout=120)
                assert logs().count("Policy reloaded") == count
                alive(all_pids)
                wait_until(lambda: notice_is((242, 102, 89)), "visible compile failure")
                # A successful compilation with a failing test must also be rejected.
                failures = logs().count("Policy reload skipped")
                protocol.write_text(modified + '\n#[cfg(test)] mod broken_reload { #[test] fn broken() { panic!("candidate test failure"); } }\n')
                wait_until(lambda: logs().count("Policy reload skipped") > failures, "test failure rejection", timeout=120)
                assert logs().count("Policy reloaded") == count
                alive(all_pids)

                # Promote another valid worker, retaining its predecessor for rollback.
                protocol.write_text(original)
                wait_until(lambda: logs().count("Policy reloaded") > count, "recovery after failed builds", timeout=120)
                alive(all_pids)
                # A compiling worker can still return malformed behavior. The
                # host's existing contract must reject it and preserve clients.
                desktop_call = 'crate::desktop::execute(method, args.get(1).ok_or("missing desktop input")?.clone())?'
                malformed = original.replace(desktop_call,
                    'if method == "Shortcut" { serde_json::json!({"bad":"result"}) } else { ' + desktop_call + ' }')
                assert malformed != original
                count = logs().count("Policy reloaded")
                rollbacks = logs().count("Policy failed; rolling back")
                protocol.write_text(malformed)
                wait_until(lambda: logs().count("Policy reloaded") > count, "malformed worker promoted for valid operations", timeout=120)
                key("ctrl+alt+Home")
                wait_until(lambda: logs().count("Policy failed; rolling back") > rollbacks, "invalid desktop result rejected")
                alive(all_pids)
                count = logs().count("Policy reloaded")
                protocol.write_text(original)
                wait_until(lambda: logs().count("Policy reloaded") > count, "recovered after invalid result", timeout=120)
                workers = subprocess.check_output(["ps", "--ppid", str(process.pid), "-o", "pid=,args="], text=True)
                workers = [(int(line.split()[0]), line) for line in workers.splitlines() if "/policy-" in line]
                assert len(workers) == 2, workers
                newest_pid, _ = max(workers, key=lambda item: int(item[1].rsplit("-", 1)[-1]))
                rollbacks = logs().count("Policy failed; rolling back")
                os.kill(newest_pid, signal.SIGKILL)
                wait_until(lambda: logs().count("Policy failed; rolling back") > rollbacks, "worker crash rollback")
                alive(all_pids)
                wait_until(lambda: notice_is((242, 102, 89)), "visible worker rollback")
                key("ctrl+alt+Return")
                wait_until(lambda: len(pids()) == len(all_pids) + 1 and client_size(len(all_pids)), "usable compositor after worker crash")
                print(json.dumps({"changed_policy": "applied", "live_shortcuts": "applied", "live_appearance": "applied", "reload_feedback": "progress, success, expiry, failure and rollback visible", "invalid_result": "rolled back", "view_history": "preserved", "manual_rebuild": "kept windows", "compile_failure": "kept current policy",
                                  "test_failure": "kept current policy", "worker_crash": "rolled back",
                                  "application_connections": "preserved", "compositor_pid": process.pid}, indent=2))
            except Exception:
                print(log_path.read_text(), file=sys.stderr)
                build_log = checkout / "target/fractalwm-dev/build.log"
                if build_log.exists():
                    print(build_log.read_text(), file=sys.stderr)
                raise
            finally:
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=5)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()


if __name__ == "__main__":
    main()
