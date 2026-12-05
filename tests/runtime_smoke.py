#!/usr/bin/env python3
"""Exercise real Wayland clients in a FractalWM window hosted by isolated Xvfb."""

import argparse
import ctypes
import ctypes.util
import fcntl
import json
import os
from pathlib import Path
import shlex
import shutil
import signal
import subprocess
import sys
import tempfile
import time

ROOT = Path(__file__).resolve().parents[1]


def client():
    """Assign a durable launch index before replacing this process with Alacritty."""
    directory = Path(os.environ["FRACTAL_SMOKE_DIR"])
    with (directory / "launch-order").open("a+") as order:
        fcntl.flock(order, fcntl.LOCK_EX)
        order.seek(0)
        index = len(order.readlines())
        order.write(f"{os.getpid()}\n")
        order.flush()
    with (directory / f"client-{index}.log").open("w") as output:
        os.dup2(output.fileno(), 1)
        os.dup2(output.fileno(), 2)
    os.execvp("alacritty", ["alacritty", "--print-events", "--config-file", "/dev/null", "-e", "cat"])


def run(*arguments):
    return subprocess.check_output(arguments, text=True, timeout=10).strip()


def wait_until(predicate, description, timeout=12):
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        value = predicate()
        if value:
            return value
        time.sleep(0.1)
    raise RuntimeError(f"Timed out: {description}")


def close_window(window):
    """Send WM_DELETE_WINDOW directly; bare Xvfb has no window manager."""
    class Data(ctypes.Union):
        _fields_ = [("bytes", ctypes.c_char * 20), ("shorts", ctypes.c_short * 10),
                    ("longs", ctypes.c_long * 5)]

    class ClientMessage(ctypes.Structure):
        _fields_ = [("type", ctypes.c_int), ("serial", ctypes.c_ulong),
                    ("send_event", ctypes.c_int), ("display", ctypes.c_void_p),
                    ("window", ctypes.c_ulong), ("message_type", ctypes.c_ulong),
                    ("format", ctypes.c_int), ("data", Data)]

    class Event(ctypes.Union):
        _fields_ = [("client", ClientMessage), ("padding", ctypes.c_long * 24)]

    library = ctypes.util.find_library("X11")
    if not library:
        raise RuntimeError("libX11 is required for the shutdown check")
    x11 = ctypes.CDLL(library)
    x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XInternAtom.argtypes = [ctypes.c_void_p, ctypes.c_char_p, ctypes.c_int]
    x11.XInternAtom.restype = ctypes.c_ulong
    x11.XSendEvent.argtypes = [ctypes.c_void_p, ctypes.c_ulong, ctypes.c_int,
                              ctypes.c_long, ctypes.POINTER(Event)]
    x11.XSendEvent.restype = ctypes.c_int
    x11.XFlush.argtypes = [ctypes.c_void_p]
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    display = x11.XOpenDisplay(None)
    if not display:
        raise RuntimeError("Could not open the isolated X display")
    try:
        event = Event()
        event.client.type = 33  # ClientMessage
        event.client.display = display
        event.client.window = int(window)
        event.client.message_type = x11.XInternAtom(display, b"WM_PROTOCOLS", False)
        event.client.format = 32
        event.client.data.longs[0] = x11.XInternAtom(display, b"WM_DELETE_WINDOW", False)
        event.client.data.longs[1] = 0  # CurrentTime
        if not x11.XSendEvent(display, int(window), False, 0, ctypes.byref(event)):
            raise RuntimeError("Could not send WM_DELETE_WINDOW")
        x11.XFlush(display)
    finally:
        x11.XCloseDisplay(display)


def smoke(binary, config, launch_key, directory):
    directory.mkdir(mode=0o700)
    local_config = directory / "config.toml"
    local_config.write_text(config.read_text())
    wrapper = directory / "client.sh"
    wrapper.write_text(f"#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(Path(__file__).resolve()))} --client\n")
    wrapper.chmod(0o700)
    environment = os.environ.copy()
    environment.pop("WAYLAND_DISPLAY", None)
    environment.pop("WAYLAND_SOCKET", None)
    environment.pop("WAYLAND_DEBUG", None)
    environment.update(XDG_RUNTIME_DIR=str(directory), FRACTAL_SMOKE_DIR=str(directory),
                       LIBGL_ALWAYS_SOFTWARE="1", RUST_LOG="fractalwm=info,warn")
    compositor_log = directory / "compositor.log"

    def client_logs():
        return sorted(directory.glob("client-*.log"), key=lambda path: int(path.stem.split("-")[1]))

    def focus_count(index, focused):
        path = directory / f"client-{index}.log"
        if not path.exists():
            return 0
        return path.read_text(errors="replace").count(f"Focused({str(focused).lower()})")

    def enters(index):
        return focus_count(index, True)

    with compositor_log.open("w") as output:
        process = subprocess.Popen([str(binary), "--config", str(local_config), "--command", str(wrapper)],
                                   cwd=ROOT, env=environment, stdout=output, stderr=subprocess.STDOUT,
                                   start_new_session=True)
        try:
            def window_id():
                if process.poll() is not None:
                    raise RuntimeError("Compositor exited before opening its window")
                result = subprocess.run(["xdotool", "search", "--name", "FractalWM"],
                                        capture_output=True, text=True, timeout=3)
                return result.stdout.splitlines()[0] if result.stdout else None

            window = wait_until(window_id, "compositor window")
            run("xdotool", "windowfocus", window)

            def key(shortcut):
                run("xdotool", "key", "--clearmodifiers", "--window", window, shortcut)
                time.sleep(0.25)

            wait_until(lambda: enters(0), "initial client focus")
            key("ctrl+alt+t")
            key(launch_key)
            wait_until(lambda: enters(1) and focus_count(0, False), "new tab focus")
            first_enters = enters(0)
            key("ctrl+alt+Page_Up")
            wait_until(lambda: enters(0) > first_enters and focus_count(1, False), "previous tab focus")
            second_enters = enters(1)
            key("ctrl+alt+Page_Down")
            wait_until(lambda: enters(1) > second_enters, "next tab focus")
            key("ctrl+alt+h")
            key(launch_key)
            wait_until(lambda: enters(2), "split inside tab focus")
            second_enters = enters(1)
            hidden_enters = enters(0)
            key("ctrl+alt+Left")
            wait_until(lambda: enters(1) > second_enters, "directional focus inside split tab")
            if enters(0) != hidden_enters:
                raise RuntimeError("Directional navigation focused a hidden tab")
            run("xdotool", "windowsize", window, "801", "601")
            wait_until(lambda: "WIDTH=801" in run("xdotool", "getwindowgeometry", "--shell", window)
                       and "HEIGHT=601" in run("xdotool", "getwindowgeometry", "--shell", window),
                       "compositor resize")
            key("ctrl+alt+Page_Up")
            wait_until(lambda: enters(0) > hidden_enters, "restore first tab after resize")
            # A successful reload changes both appearance and the launch shortcut.
            local_config.write_text('[keybindings]\nlaunch = "Super+F12"\n[appearance]\nmargin = 28\ngap = 8\nbackground = [0.2, 0.1, 0.1, 1.0]\n')
            key("ctrl+alt+r")
            wait_until(lambda: "Configuration reloaded" in compositor_log.read_text(), "valid configuration reload")
            key("super+F12")
            wait_until(lambda: enters(3), "launch with reloaded shortcut")
            local_config.write_text('[appearance]\ngap = -1\n')
            key("ctrl+alt+r")
            wait_until(lambda: "Configuration reload rejected" in compositor_log.read_text(), "invalid reload rejection")
            key("super+F12")
            wait_until(lambda: enters(4), "invalid reload preserves active shortcut")
            close_window(window)
            returncode = process.wait(timeout=8)
            if returncode:
                raise RuntimeError(f"Compositor exit code: {returncode}")
            logs = "\n".join(path.read_text(errors="replace") for path in client_logs())
            logs += "\n" + compositor_log.read_text()
            errors = [line for line in logs.splitlines() if any(token in line.lower() for token in
                      ["panicked at", "protocol error", "egl_bad_surface", "failed to render frame"])]
            if errors:
                raise RuntimeError("Runtime errors: " + "\n".join(errors))
            pids = [int(pid) for pid in (directory / "launch-order").read_text().splitlines()]
            for pid in pids:
                try:
                    os.kill(pid, 0)
                except ProcessLookupError:
                    continue
                raise RuntimeError(f"Client {pid} survived compositor shutdown")
            return {"launch_binding": launch_key, "clients": len(client_logs()),
                    "focus_enters": [enters(index) for index in range(len(client_logs()))], "clean_exit": returncode}
        except Exception:
            print(compositor_log.read_text(), file=sys.stderr)
            for path in client_logs():
                relevant = [line for line in path.read_text(errors="replace").splitlines()
                            if "Focused(" in line or "error" in line.lower()]
                print(path.name + "\n" + "\n".join(relevant), file=sys.stderr)
            raise
        finally:
            # Only signal the process group created for this trial, including test clients.
            try:
                os.killpg(process.pid, signal.SIGTERM)
            except ProcessLookupError:
                pass
            try:
                process.wait(timeout=3)
            except subprocess.TimeoutExpired:
                os.killpg(process.pid, signal.SIGKILL)
                process.wait(timeout=3)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, default=ROOT / "target/debug/fractalwm")
    parser.add_argument("--config", type=Path, default=ROOT / "config.example.toml",
                        help="default-bindings config to exercise before the remapped configuration")
    parser.add_argument("--client", action="store_true", help=argparse.SUPPRESS)
    arguments = parser.parse_args()
    if arguments.client:
        client()
    for dependency in ["alacritty", "xdotool"]:
        if not shutil.which(dependency):
            parser.error(f"missing dependency: {dependency}")
    if not os.environ.get("DISPLAY"):
        parser.error("run under xvfb-run -a to provide an isolated X server")
    if not arguments.binary.is_file():
        parser.error("build the compositor first with cargo build --locked")
    with tempfile.TemporaryDirectory(prefix="fractalwm-smoke-") as temporary:
        directory = Path(temporary)
        results = [smoke(arguments.binary.resolve(), arguments.config.resolve(),
                         "ctrl+alt+Return", directory / "defaults")]
        remapped = directory / "remapped.toml"
        remapped.write_text('[keybindings]\nlaunch = "Super+Return"\n[appearance]\nmargin = 24\ngap = 12\n')
        results.append(smoke(arguments.binary.resolve(), remapped, "super+Return", directory / "remapped"))
        print(json.dumps({"result": "passed", "scenarios": results, "checks": [
            "tab creation and cycling", "splits inside tabs", "hidden tabs excluded from directional focus",
            "resize and tab restoration", "remapped launch binding", "valid and invalid configuration reload",
            "clean compositor and client shutdown"]}, indent=2))


if __name__ == "__main__":
    main()
