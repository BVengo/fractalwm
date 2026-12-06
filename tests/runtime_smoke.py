#!/usr/bin/env python3
"""Exercise real Wayland clients in a FractalWM window hosted by isolated Xvfb."""

import argparse
import ctypes
import ctypes.util
from contextlib import contextmanager
import fcntl
import json
import os
import re
import tomllib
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
    # The full interaction scenario uses client 2 to test native move requests.
    # Record its negotiated decoration mode: an SSD client has no client titlebar.
    if index == 2:
        os.environ["WAYLAND_DEBUG"] = "1"
    os.execvp("alacritty", ["alacritty", "--title", f"Notes {index}", "--print-events", "--config-file", "/dev/null", "-e", "cat"])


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


@contextmanager
def foreign_focus_window():
    """Provide a private X11 focus target without adding a desktop dependency."""
    library = ctypes.util.find_library("X11")
    if not library:
        raise RuntimeError("libX11 is required for the focus-loss check")
    x11 = ctypes.CDLL(library)
    x11.XOpenDisplay.argtypes = [ctypes.c_char_p]
    x11.XOpenDisplay.restype = ctypes.c_void_p
    x11.XDefaultRootWindow.argtypes = [ctypes.c_void_p]
    x11.XDefaultRootWindow.restype = ctypes.c_ulong
    x11.XCreateSimpleWindow.argtypes = [ctypes.c_void_p, ctypes.c_ulong,
                                      ctypes.c_int, ctypes.c_int, ctypes.c_uint,
                                      ctypes.c_uint, ctypes.c_uint, ctypes.c_ulong, ctypes.c_ulong]
    x11.XCreateSimpleWindow.restype = ctypes.c_ulong
    for function in [x11.XMapWindow, x11.XDestroyWindow]:
        function.argtypes = [ctypes.c_void_p, ctypes.c_ulong]
    x11.XSync.argtypes = [ctypes.c_void_p, ctypes.c_int]
    x11.XCloseDisplay.argtypes = [ctypes.c_void_p]
    display = x11.XOpenDisplay(None)
    if not display:
        raise RuntimeError("Could not open the isolated X display")
    window = None
    try:
        window = x11.XCreateSimpleWindow(display, x11.XDefaultRootWindow(display),
                                        0, 0, 1, 1, 0, 0, 0)
        x11.XMapWindow(display, window)
        x11.XSync(display, False)
        yield str(window)
    finally:
        if window:
            x11.XDestroyWindow(display, window)
            x11.XSync(display, False)
        x11.XCloseDisplay(display)


def smoke(binary, config, launch_key, directory, screenshots=None, *, reference_layout=False, interaction_only=False, keybindings_only=False):
    directory.mkdir(mode=0o700)
    local_config = directory / "config.toml"
    local_config.write_text(config.read_text())
    input_modifier = tomllib.loads(config.read_text()).get("input", {}).get("modifier", "Ctrl+Alt")
    gesture_keys = ("super",) if input_modifier in ("Meta", "Super", "Logo") else ("ctrl", "alt")

    def write_config(text):
        if gesture_keys == ("super",):
            text = text.replace("Ctrl+Alt+", "Meta+")
        if "input" not in tomllib.loads(text):
            text += f'\n[input]\nmodifier = "{input_modifier}"\n'
        local_config.write_text(text)

    def hold_modifiers(pressed):
        command = "keydown" if pressed else "keyup"
        run("xdotool", *[part for modifier in gesture_keys for part in (command, modifier)])
    wrapper = directory / "client.sh"
    wrapper.write_text(f"#!/bin/sh\nexec {shlex.quote(sys.executable)} {shlex.quote(str(Path(__file__).resolve()))} --client\n")
    wrapper.chmod(0o700)
    environment = os.environ.copy()
    environment.pop("WAYLAND_DISPLAY", None)
    environment.pop("WAYLAND_SOCKET", None)
    environment.pop("WAYLAND_DEBUG", None)
    environment.update(XDG_RUNTIME_DIR=str(directory), FRACTAL_SMOKE_DIR=str(directory),
                       LIBGL_ALWAYS_SOFTWARE="1", RUST_LOG="fractalwm=debug,warn")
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

    def client_size(index):
        path = directory / f"client-{index}.log"
        events = re.findall(r"Resized\(PhysicalSize \{ width: (\d+), height: (\d+) \}\)",
                            path.read_text(errors="replace")) if path.exists() else []
        return tuple(map(int, events[-1])) if events else None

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

            def capture(name):
                if screenshots:
                    run("import", "-window", window, str(screenshots / f"{directory.name}-{name}.png"))

            def key(shortcut):
                if gesture_keys == ("super",):
                    shortcut = shortcut.replace("ctrl+alt+", "super+")
                run("xdotool", "key", "--clearmodifiers", "--window", window, shortcut)
                time.sleep(0.25)

            def mouse(x, y):
                run("xdotool", "mousemove", "--window", window, str(x), str(y))
                time.sleep(0.15)

            def drag(start, destination, *, modifiers=False, snapshot=None):
                mouse(*start)
                if modifiers:
                    hold_modifiers(True)
                button = "1"
                run("xdotool", "mousedown", button)
                mouse(*destination)
                if snapshot:
                    capture(snapshot)
                run("xdotool", "mouseup", button)
                if modifiers:
                    hold_modifiers(False)

            wait_until(lambda: enters(0), "initial client focus")
            display_width, display_height = map(int, run("xdotool", "getdisplaygeometry").split())
            # Keep the whole window inside Xvfb so pointer coordinates cannot be clamped.
            width, height = min(801, display_width - 20), min(601, display_height - 20)
            if width < 400 or height < 300:
                raise RuntimeError("Runtime test needs an X display of at least 420x320")
            run("xdotool", "windowsize", window, str(width), str(height))
            wait_until(lambda: f"WIDTH={width}" in run("xdotool", "getwindowgeometry", "--shell", window)
                       and f"HEIGHT={height}" in run("xdotool", "getwindowgeometry", "--shell", window),
                       "compositor resize")
            appearance = tomllib.loads(local_config.read_text()).get("appearance", {})
            margin = appearance.get("margin", 16)
            gap = appearance.get("gap", 16)
            border = appearance.get("border_width", 2)
            if keybindings_only:
                # Help is modal: launch shortcuts and pointer clicks must not affect clients.
                key("ctrl+alt+slash")
                capture("active-keybindings")
                for _ in range(14):
                    key("Down")
                capture("zoom-keybindings")
                key(launch_key)
                key("Down")
                mouse(width // 2, height // 2)
                run("xdotool", "click", "1")
                if len(client_logs()) != 1:
                    raise RuntimeError("Help modal allowed an application launch")
                key("Escape")
                key("ctrl+alt+slash")
                key("ctrl+alt+slash")  # The configured help binding also closes it.
                write_config('[keybindings]\nshow_keybindings = "Ctrl+Alt+B"\nlaunch = "Ctrl+Alt+Y"\nfocus_left = ""\n')
                key("ctrl+alt+r")
                wait_until(lambda: "Configuration reloaded" in compositor_log.read_text(), "help configuration reload")
                key("ctrl+alt+b")
                capture("remapped-keybindings")
                key("ctrl+alt+y")
                if len(client_logs()) != 1:
                    raise RuntimeError("Remapped help shortcut failed to open modal")
                key("Escape")
                key("ctrl+alt+y")
                wait_until(lambda: enters(1), "launch after closing remapped help")
                previous_focus = enters(0)
                key("ctrl+alt+shift+q")
                wait_until(lambda: "CloseRequested" in (directory / "client-1.log").read_text(),
                           "close request delivered to focused client")
                wait_until(lambda: enters(0) > previous_focus, "focus returns after closing client")
                key("ctrl+alt+shift+q")
                wait_until(lambda: "CloseRequested" in (directory / "client-0.log").read_text(),
                           "close request delivered to last client")
                key("ctrl+alt+shift+q")  # Closing with no focus is harmless.
                close_window(window)
                if process.wait(timeout=8):
                    raise RuntimeError("Compositor failed to close after help test")
                return {"input_modifier": input_modifier, "help_modal": "passed", "reload": "passed"}
            key(launch_key)
            wait_until(lambda: enters(1) and focus_count(0, False), "new horizontal tile focus")
            half_width = (width - 2 * margin - gap) // 2 - 2 * border
            wait_until(lambda: client_size(0) and client_size(0)[0] == half_width,
                       "new window uses configured horizontal placement")
            if interaction_only:
                tab_height = appearance.get("tab_height", 28)
                bar_y = margin + tab_height // 2
                original_sizes = (client_size(0), client_size(1))
                for scaling in (False, True):
                    mouse(width // 2, height // 2)
                    hold_modifiers(True)
                    if scaling:
                        run("xdotool", "keydown", "shift")
                    run("xdotool", "mousedown", "2")
                    mouse(width // 2 + 60, height // 2 - 60)
                    if (client_size(0), client_size(1)) != original_sizes:
                        raise RuntimeError("Camera gesture reconfigured client content during motion")
                    key("Escape")
                    run("xdotool", "mouseup", "2")
                    if scaling:
                        run("xdotool", "keyup", "shift")
                    hold_modifiers(False)
                    wait_until(lambda: (client_size(0), client_size(1)) == original_sizes,
                               "camera gesture cancellation restores view and content sizes")
                key("ctrl+alt+Left")
                before = enters(1)
                mouse(3 * width // 4, height // 2)
                hold_modifiers(True)
                run("xdotool", "click", "4")
                hold_modifiers(False)
                wait_until(lambda: enters(1) > before and client_size(1)[0] == width - 2 * margin - 2 * border,
                           "pointer framing transfers focus from a hidden client to its destination")
                hidden_focus = enters(0)
                key("ctrl+alt+Left")
                if enters(0) != hidden_focus:
                    raise RuntimeError("Directional focus escaped the framed view")
                key("ctrl+alt+h")
                key("ctrl+alt+space")
                wait_until(lambda: (client_size(0), client_size(1)) == original_sizes,
                           "overview restores sizes after framed keyboard movement")
                before = enters(0)
                mouse(width // 4, height // 2)
                run("xdotool", "click", "1")
                wait_until(lambda: enters(0) > before, "framed keyboard movement preserves hidden sibling order")
                key("ctrl+alt+Right")
                key(launch_key)
                wait_until(lambda: enters(2), "third client for indexed insertion")
                drag((width - margin - 50, height // 2), (width // 4, height // 2), modifiers=True, snapshot="initial-tab-merge")
                capture("initial-tab-merge-released")
                wait_until(lambda: client_size(2) and abs(client_size(2)[0] - half_width) <= 1,
                           "left tab group alongside a standalone window")
                drag((3 * width // 4, height // 2), (margin + 110, bar_y),
                     modifiers=True, snapshot="indexed-tab-insertion")
                wait_until(lambda: client_size(1) and client_size(1)[0] == width - 2 * margin - 2 * border,
                           "external window joins tab bar")
                previous = enters(2)
                key("ctrl+alt+Page_Down")
                wait_until(lambda: enters(2) > previous, "external tab inserted before the pointed tab")
                previous = enters(0)
                key("ctrl+alt+Page_Down")
                wait_until(lambda: enters(0) > previous, "tab sequence wraps to its first member")
                previous = enters(0)
                mouse(margin + 150, bar_y)
                run("xdotool", "mousedown", "1")
                mouse(width - margin - 5, height // 2)
                key("Escape")
                run("xdotool", "mouseup", "1")
                wait_until(lambda: enters(0) > previous, "cancelled inactive-tab drag restores prior focus")
                previous = enters(1)
                key("ctrl+alt+Page_Down")
                wait_until(lambda: enters(1) > previous, "cancelled inactive-tab drag restores order")
                key("ctrl+alt+Page_Up")
                key(launch_key)
                wait_until(lambda: enters(3), "standalone destination for whole-group move")
                drag((3 * width // 4, height // 2), (width - 3, height // 2), modifiers=True)
                wait_until(lambda: client_size(3) and abs(client_size(3)[0] - half_width) <= 1,
                           "new client docks outside tab group")
                drag((width // 2, height // 2), (3 * width // 4, height // 2))
                drag((margin + 330, bar_y), (width - margin - 40, height // 2),
                     snapshot="whole-bar-group-move")
                previous = enters(3)
                mouse(margin + 30, bar_y)
                run("xdotool", "click", "1")
                wait_until(lambda: enters(3) > previous and client_size(3)[0] == width - 2 * margin - 2 * border,
                           "empty tab-bar drag moves the entire group into destination")
                previous = enters(0)
                mouse(margin + 150, bar_y)
                run("xdotool", "click", "1")
                wait_until(lambda: enters(0) > previous, "moved group retains first tab")
                previous = enters(1)
                key("ctrl+alt+Page_Down")
                wait_until(lambda: enters(1) > previous, "moved group retains second tab")
                previous = enters(2)
                key("ctrl+alt+Page_Down")
                wait_until(lambda: enters(2) > previous, "moved group retains third tab")
                close_window(window)
                returncode = process.wait(timeout=8)
                if returncode:
                    raise RuntimeError(f"Compositor exit code: {returncode}")
                return {"input_modifier": input_modifier, "clients": len(client_logs()),
                        "indexed_tab_insertion": True, "whole_group_drag": True,
                        "inactive_tab_cancel_restores_focus": True, "clean_exit": returncode}
            if reference_layout:
                # Check the weighted TypeScript layout rules with real clients.
                key(launch_key)
                wait_until(lambda: enters(2), "third reference column")

                def widths_match(expected):
                    return all(client_size(index) and abs(client_size(index)[0] - outer + 2 * border) <= 1
                               for index, outer in expected.items())

                available = width - 2 * margin - 2 * gap
                wait_until(lambda: widths_match({0: available / 2, 1: available / 4, 2: available / 4}),
                           "explicit split halves only focused column")
                capture("reference-three-columns")
                key("ctrl+alt+Left")
                key("ctrl+alt+h")
                wait_until(lambda: widths_match({1: available / 4, 0: available / 2, 2: available / 4}),
                           "middle column moves left with its own width and third column unchanged")
                before = enters(1)
                mouse(width - margin - 50, height // 2)
                run("xdotool", "click", "1")
                mouse(int(margin + available / 8), height // 2)
                run("xdotool", "click", "1")
                wait_until(lambda: enters(1) > before, "keyboard move placed middle column at left")
                key("ctrl+alt+l")
                wait_until(lambda: widths_match({0: available / 2, 1: available / 4, 2: available / 4}),
                           "reverse keyboard movement restores original column widths")
                middle_x = margin + available / 2 + gap + available / 8
                drag((int(middle_x), height // 2), (margin + 3, height // 2), modifiers=True)
                wait_until(lambda: widths_match({0: available / 3, 1: available / 3, 2: available / 3}),
                           "mouse docking retains reference one-third incoming share")
                key("ctrl+alt+shift+Right")
                share = 1 / 3 + 0.05
                wait_until(lambda: widths_match({1: available * share, 0: available * (1 / 3 - 0.05),
                                                 2: available / 3}),
                           "three-column seam resize changes only adjacent pair")
                capture("reference-adjacent-resize")
                seam = margin + client_size(1)[0] + 2 * border + gap // 2
                drag((seam, height // 2), (seam + 12, height // 2))
                wait_until(lambda: widths_match({1: available * share + 12,
                                                 0: available * (1 / 3 - 0.05) - 12,
                                                 2: available / 3}),
                           "multi-column mouse resize follows pointer pixels and leaves third column unchanged")
                drag((seam + 12, height // 2), (seam, height // 2))
                wait_until(lambda: widths_match({1: available * share, 0: available * (1 / 3 - 0.05),
                                                 2: available / 3}),
                           "reverse mouse seam drag restores three-column proportions")
                # The middle column's share goes to its next neighbor, not all columns.
                pids = [int(pid) for pid in (directory / "launch-order").read_text().splitlines()]
                os.kill(pids[0], signal.SIGTERM)
                available_two = width - 2 * margin - gap
                wait_until(lambda: widths_match({1: available_two * share, 2: available_two * (1 - share)}),
                           "closing middle column transfers weight to next neighbor")
                key("ctrl+alt+l")
                wait_until(lambda: widths_match({1: available_two * share, 2: available_two * (1 - share)}),
                           "keyboard movement after removal preserves panel widths")
                source_x = margin + available_two * (1 - share) + gap + available_two * share / 2
                drag((int(source_x), height // 2), (margin + 3, height // 2), modifiers=True)
                wait_until(lambda: widths_match({1: available_two / 2, 2: available_two / 2}),
                           "mouse re-docking after keyboard movement uses reference equal shares")
                capture("reference-removed-and-moved")
                close_window(window)
                returncode = process.wait(timeout=8)
                if returncode:
                    raise RuntimeError(f"Reference compositor exit code: {returncode}")
                return {"input_modifier": input_modifier, "clients": len(client_logs()),
                        "reference_layout": True, "clean_exit": returncode}
            # Keyboard zoom follows focus even when the pointer rests elsewhere.
            # Test the physical shifted + key and keypad keys as well as bare =.
            split_sizes = (client_size(0), client_size(1))
            full_tile = (width - 2 * margin - 2 * border, client_size(1)[1])
            mouse(width // 4, height // 2)
            unfocused_enters = enters(0)
            zoom_keys = [("ctrl+alt+equal", "ctrl+alt+minus"),
                         ("ctrl+alt+shift+equal", "ctrl+alt+minus")]
            # X11 consumes Ctrl+Alt+KP_Add/Subtract for display mode switching.
            # Exercise physical keypad keys with Meta; unit tests cover both profiles.
            if gesture_keys == ("super",):
                zoom_keys.append(("ctrl+alt+KP_Add", "ctrl+alt+KP_Subtract"))
            for zoom_in_key, zoom_out_key in zoom_keys:
                key(zoom_in_key)
                wait_until(lambda: client_size(1) == full_tile,
                           f"{zoom_in_key} frames focused panel instead of hovered panel")
                if enters(0) != unfocused_enters:
                    raise RuntimeError("Keyboard zoom moved focus to the panel under the pointer")
                key(zoom_out_key)
                wait_until(lambda: (client_size(0), client_size(1)) == split_sizes,
                           f"{zoom_out_key} restores both panel sizes")
            key("ctrl+alt+Home")
            wait_until(lambda: client_size(1) == full_tile, "maximize focused panel")
            key("ctrl+alt+Home")
            wait_until(lambda: (client_size(0), client_size(1)) == split_sizes,
                       "repeating maximize restores its exact prior framing")
            key("ctrl+alt+Home")
            wait_until(lambda: client_size(1) == full_tile, "maximize before overview toggle")
            key("ctrl+alt+space")
            wait_until(lambda: (client_size(0), client_size(1)) == split_sizes, "overview shows complete layout")
            key("ctrl+alt+space")
            wait_until(lambda: client_size(1) == full_tile, "overview toggles back to prior framing")
            key("ctrl+alt+space")
            wait_until(lambda: (client_size(0), client_size(1)) == split_sizes,
                       "overview returns to complete layout again")
            # Camera framing changes client geometry without editing the tree.
            key("ctrl+alt+Home")
            wait_until(lambda: client_size(1) == full_tile, "frame focused panel")
            capture("framed-panel")
            key("ctrl+alt+minus")
            wait_until(lambda: client_size(1) and client_size(1)[0] == half_width,
                       "zoom out restores parent split")
            key("ctrl+alt+bracketleft")
            wait_until(lambda: client_size(1) == full_tile, "view back restores framing")
            key("ctrl+alt+bracketright")
            wait_until(lambda: client_size(1) and client_size(1)[0] == half_width,
                       "view forward restores parent")

            def select_region(start, end, *, cancel=False):
                mouse(*start)
                hold_modifiers(True)
                run("xdotool", "mousedown", "3")
                mouse(*end)
                capture("region-cancel" if cancel else "region-preview")
                if cancel:
                    key("Escape")
                run("xdotool", "mouseup", "3")
                hold_modifiers(False)

            select_region((margin + 5, margin + 5), (margin + 105, height - margin - 5))
            wait_until(lambda: client_size(0) == full_tile,
                       "narrow rectangle chooses spatial target without containing its centre")
            key("ctrl+alt+space")
            wait_until(lambda: client_size(0) and client_size(0)[0] == half_width,
                       "overview restores layout after narrow rectangle")
            select_region((margin + 5, margin + 5), (width // 2 - gap, height - margin - 5))
            wait_until(lambda: client_size(0) == full_tile, "rectangle frames selected panel")
            capture("region-framed")
            key("ctrl+alt+space")
            wait_until(lambda: client_size(0) and client_size(0)[0] == half_width,
                       "show everything restores region layout")
            select_region((margin + 5, margin + 5), (width // 2 - gap, height - margin - 5), cancel=True)
            if client_size(0)[0] != half_width:
                raise RuntimeError("Cancelled region selection changed the view")
            # Modified wheel zooms toward the pointer, ordinary input resumes afterward.
            mouse(width // 4, height // 2)
            hold_modifiers(True)
            run("xdotool", "click", "4")
            hold_modifiers(False)
            wait_until(lambda: client_size(0) == full_tile, "modified wheel zoom toward pointer")
            key("ctrl+alt+space")
            wait_until(lambda: client_size(0) and client_size(0)[0] == half_width, "wheel zoom reset")
            mouse(width // 4, height // 2)
            run("xdotool", "click", "1")
            key("ctrl+alt+l")
            before = enters(1)
            mouse(width // 4, height // 2)
            run("xdotool", "click", "1")
            wait_until(lambda: enters(1) > before, "keyboard move puts other panel on left")
            # Moving the newly focused left panel right restores the original ordering.
            key("ctrl+alt+l")
            before = enters(0)
            mouse(width // 4, height // 2)
            run("xdotool", "click", "1")
            wait_until(lambda: enters(0) > before, "keyboard movement preserves panels and ordering")
            # Output-edge docking works even in the margin outside tile bounds.
            drag((width - 100, height // 2), (3, height // 2),
                 modifiers=True, snapshot="view-left-dock")
            before = enters(0)
            mouse(width - 100, height // 2)
            run("xdotool", "click", "1")
            wait_until(lambda: enters(0) > before, "output edge docks beside entire view")
            drag((width // 4, height // 2), (width - 3, height // 2), modifiers=True)
            before = enters(0)
            mouse(width // 4, height // 2)
            run("xdotool", "click", "1")
            wait_until(lambda: enters(0) > before, "opposite edge restores panel order")
            # Tabbing is created by docking the right window in the left tile's center.
            drag((width - 100, height // 2), (width // 4, height // 2),
                 modifiers=True, snapshot="combine-preview")
            wait_until(lambda: client_size(1) and client_size(1)[0] == width - 2 * margin - 2 * border,
                       "center drop combines windows as tabs")
            # Tear an active tab out at its content edge, then combine it again.
            drag((margin + 150, margin + 10), (width - margin - 5, height // 2),
                 snapshot="tile-right-preview")
            wait_until(lambda: client_size(0) and client_size(0)[0] == half_width
                       and client_size(1) and client_size(1)[0] < width - 2 * margin - 2 * border,
                       "edge drop tears tab out into a tile")
            drag((width - 100, height // 2), (width // 4, height // 2), modifiers=True)
            wait_until(lambda: client_size(1) and client_size(1)[0] == width - 2 * margin - 2 * border,
                       "center drop combines the tiles again")
            first_enters = enters(0)
            key("ctrl+alt+Page_Up")
            wait_until(lambda: enters(0) > first_enters and focus_count(1, False), "previous tab focus")
            second_enters = enters(1)
            key("ctrl+alt+Page_Down")
            wait_until(lambda: enters(1) > second_enters, "next tab focus")
            key(launch_key)
            wait_until(lambda: enters(2), "new window splits focused leaf inside tab")
            second_enters = enters(1)
            hidden_enters = enters(0)
            key("ctrl+alt+Left")
            wait_until(lambda: enters(1) > second_enters, "directional focus inside split tab")
            if enters(0) != hidden_enters:
                raise RuntimeError("Directional navigation focused a hidden tab")
            # Resize a real split, then ensure fullscreen restores that exact size.
            expected_width = (width - 2 * margin - gap) // 2 - 2 * border
            original_size = wait_until(lambda: client_size(1) if client_size(1)
                                      and client_size(1)[0] == expected_width else None,
                                      "client acknowledges resized output")
            key("ctrl+alt+shift+Right")
            grown_size = wait_until(lambda: client_size(1) if client_size(1)
                                    and client_size(1)[0] > original_size[0] else None,
                                    "split proportion increased")
            key("ctrl+alt+shift+Left")
            wait_until(lambda: client_size(1) == original_size,
                       "opposite resize reverses the same split boundary")
            key("ctrl+alt+shift+Left")
            wait_until(lambda: client_size(1) and client_size(1)[0] < original_size[0],
                       "focused panel can shrink below its original width")
            key("ctrl+alt+shift+Right")
            wait_until(lambda: client_size(1) == original_size, "shrink resize reverses exactly")
            key("ctrl+alt+shift+Right")
            wait_until(lambda: client_size(1) == grown_size, "restore unequal split proportions")
            narrow_size = wait_until(lambda: client_size(2) if client_size(2)
                                     and client_size(2)[0] < original_size[0] else None,
                                     "sibling acknowledges unequal slot size")
            lost_focus = focus_count(1, False)
            key("ctrl+alt+l")
            wait_until(lambda: client_size(1) and client_size(2)
                       and abs(client_size(1)[0] - grown_size[0]) <= 1
                       and abs(client_size(2)[0] - narrow_size[0]) <= 1
                       and client_size(1)[1] == grown_size[1] and client_size(2)[1] == narrow_size[1],
                       "keyboard movement preserves each unequal panel size apart from pixel rounding")
            key("ctrl+alt+h")
            wait_until(lambda: client_size(1) == grown_size and client_size(2) == narrow_size,
                       "reverse keyboard movement preserves unequal panel sizes")
            if focus_count(1, False) != lost_focus:
                raise RuntimeError("Keyboard movement lost focus on the moved panel")
            # A plain gap drag resizes the existing seam, with Escape rolling it back.
            seam_x = margin + grown_size[0] + 2 * border + gap // 2
            mouse(seam_x, height // 2)
            run("xdotool", "mousedown", "1")
            mouse(seam_x + 35, height // 2)
            wait_until(lambda: client_size(1) and client_size(1)[0] > grown_size[0],
                       "gap drag resizes adjacent panels live")
            key("Escape")
            run("xdotool", "mouseup", "1")
            wait_until(lambda: client_size(1) == grown_size and client_size(2) == narrow_size,
                       "Escape restores exact proportions after seam drag")
            # A host WM may steal focus while a gesture/modifier is held. Release
            # outside FractalWM, then verify rollback and ordinary input recovery.
            with foreign_focus_window() as foreign:
                mouse(seam_x, height // 2)
                run("xdotool", "mousedown", "1")
                mouse(seam_x + 35, height // 2)
                wait_until(lambda: client_size(1) and client_size(1)[0] > grown_size[0],
                           "seam resize before host focus loss")
                hold_modifiers(True)
                run("xdotool", "windowfocus", "--sync", foreign)
                time.sleep(0.15)
                run("xdotool", "mouseup", "1")
                hold_modifiers(False)
                run("xdotool", "windowfocus", "--sync", window)
                wait_until(lambda: client_size(1) == grown_size and client_size(2) == narrow_size,
                           "host focus loss cancels seam resize exactly")
            presses = (directory / "client-1.log").read_text().count("state: Pressed, button: Left")
            mouse(width // 4, height // 2)
            run("xdotool", "click", "1")
            wait_until(lambda: (directory / "client-1.log").read_text().count(
                       "state: Pressed, button: Left") > presses,
                       "ordinary client click after host focus loss clears held modifiers")
            drag((seam_x, height // 2), (seam_x + 25, height // 2), snapshot="seam-resize")
            grown_size = wait_until(lambda: client_size(1) if client_size(1)
                                    and client_size(1)[0] > grown_size[0] else None,
                                    "released seam drag preserves new size")
            narrow_size = wait_until(lambda: client_size(2) if client_size(2)
                                     and client_size(2)[0] < narrow_size[0] else None,
                                     "seam drag redistributes space to adjacent panel")
            # Resizing a single-panel frame must not change invisible split boundaries.
            key("ctrl+alt+Home")
            framed_size = wait_until(lambda: client_size(1) if client_size(1)
                                     and client_size(1)[0] == full_tile[0] else None,
                                     "frame panel before invisible-boundary resize check")
            for resize_key in ["Left", "Right", "Up", "Down"]:
                key(f"ctrl+alt+shift+{resize_key}")
                if client_size(1) != framed_size:
                    raise RuntimeError("Resizing a single-panel frame changed visible geometry")
            key("ctrl+alt+space")
            wait_until(lambda: client_size(1) == grown_size and client_size(2) == narrow_size,
                       "framed resize leaves hidden tree proportions unchanged")
            # The selected split group fills the output without its outer tab strip.
            # Stepping out again restores the complete tab hierarchy and proportions.
            key("ctrl+alt+Home")
            wait_until(lambda: client_size(1) and client_size(1)[0] == full_tile[0],
                       "frame leaf inside nested tab split")
            key("ctrl+alt+minus")
            group_size = (grown_size[0], grown_size[1] + appearance.get("tab_height", 28))
            wait_until(lambda: client_size(1) == group_size, "zoom out frames enclosing split group")
            key("ctrl+alt+minus")
            wait_until(lambda: client_size(1) == grown_size, "zoom out restores outer tab group")
            select_region((margin + 2, margin + appearance.get("tab_height", 28) + 2),
                          (width - margin - 2, height - margin - 2))
            wait_until(lambda: client_size(1) == group_size and client_size(2)
                       and client_size(2)[1] == group_size[1], "rectangle frames multiple panels together")
            capture("region-framed-group")
            key("ctrl+alt+space")
            wait_until(lambda: client_size(1) == grown_size, "show everything restores selected group")
            capture("split")
            key("ctrl+alt+f")
            wait_until(lambda: client_size(1) == (width, height), "fullscreen fills output")
            capture("fullscreen")
            key("ctrl+alt+f")
            wait_until(lambda: client_size(1) == grown_size, "fullscreen restores split proportion")
            key("ctrl+alt+Page_Up")
            wait_until(lambda: enters(0) > hidden_enters, "restore first tab after resize")

            def click_tab(x, index):
                before = enters(index)
                mouse(x, margin + 10)
                run("xdotool", "click", "1")
                wait_until(lambda: enters(index) > before, "click selects graphical tab")

            click_tab(margin + 150, 1)
            # Border and native title-bar drags need no modifier keys. Cancel both
            # to retain the split for the existing content-drag scenario.
            mouse(margin, height // 2)
            run("xdotool", "mousedown", "1")
            mouse(width - 100, height // 2)
            wait_until(lambda: "Starting border layout drag" in compositor_log.read_text(), "plain border drag")
            key("Escape")
            run("xdotool", "mouseup", "1")
            server_decorated = re.search(
                r"zxdg_toplevel_decoration_v1[^\n]*\.configure\(2\)",
                (directory / "client-2.log").read_text(errors="replace"),
            )
            if server_decorated:
                # Client-side titlebar move requests cannot occur in this mode.
                # Plain border dragging above covers the undecorated frame; focus
                # the right client before checking ordinary input on the left.
                mouse(width - 150, height // 2)
                run("xdotool", "click", "1")
            else:
                mouse(width - 150, margin + appearance.get("tab_height", 28) + border + 15)
                run("xdotool", "mousedown", "1")
                mouse(width // 4, height // 2)
                wait_until(lambda: "Starting titlebar layout drag" in compositor_log.read_text(), "native titlebar drag")
                key("Escape")
                run("xdotool", "mouseup", "1")
            before = enters(1)
            mouse(width // 4, height // 2)
            run("xdotool", "click", "1")
            wait_until(lambda: enters(1) > before, "ordinary client input after titlebar drag")
            # Move the right window into a tab with the left window.
            before = enters(2)
            mouse(width - 100, height // 2)
            hold_modifiers(True)
            run("xdotool", "mousedown", "1")
            mouse(width // 4, height // 2)
            capture("drop-preview")
            run("xdotool", "mouseup", "1")
            hold_modifiers(False)
            wait_until(lambda: enters(2) > before, "window drag focuses moved window")
            before = enters(1)
            key("ctrl+alt+Page_Up")
            wait_until(lambda: enters(1) > before, "window drop creates selectable tab")
            click_tab(margin + 30, 0)
            # Move the first root tab after the last, retaining its contents.
            mouse(margin + 30, margin + 10)
            run("xdotool", "mousedown", "1")
            mouse(margin + 280, margin + 10)
            run("xdotool", "mouseup", "1")
            before = enters(1)
            key("ctrl+alt+Page_Down")
            wait_until(lambda: enters(1) > before, "reordered root tab retains its contents")
            click_tab(margin + 250, 0)
            # Move the same tab back before the first tab.
            mouse(margin + 280, margin + 10)
            run("xdotool", "mousedown", "1")
            mouse(margin + 30, margin + 10)
            run("xdotool", "mouseup", "1")
            before = enters(1)
            key("ctrl+alt+Page_Down")
            wait_until(lambda: enters(1) > before, "tab can move before a destination")
            click_tab(margin + 30, 0)
            # Cancel a move that would reorder the first tab to the end.
            mouse(margin + 30, margin + 10)
            run("xdotool", "mousedown", "1")
            mouse(margin + 280, margin + 10)
            key("Escape")
            run("xdotool", "mouseup", "1")
            click_tab(margin + 250, 2)
            click_tab(margin + 30, 0)
            capture("tabs")
            # A successful reload changes both appearance and the launch shortcut.
            write_config('[keybindings]\nlaunch = "Ctrl+Alt+Y"\n[appearance]\nmargin = 28\ngap = 8\nborder_width = 6\ntab_height = 36\nborder_active = [0.9, 0.5, 0.3, 1.0]\ntab_active = [0.4, 0.2, 0.1, 1.0]\nbackground = [0.2, 0.1, 0.1, 1.0]\n')
            key("ctrl+alt+r")
            wait_until(lambda: "Configuration reloaded" in compositor_log.read_text(), "valid configuration reload")
            key("ctrl+alt+y")
            wait_until(lambda: enters(3), "launch with reloaded shortcut")
            capture("reloaded-appearance")
            key("ctrl+alt+slash")
            capture("reloaded-keybindings")
            key("Escape")
            valid_config = local_config.read_text()
            write_config('[appearance]\ngap = -1\n')
            key("ctrl+alt+r")
            wait_until(lambda: "Configuration reload rejected" in compositor_log.read_text(), "invalid reload rejection")
            key("ctrl+alt+y")
            wait_until(lambda: enters(4), "invalid reload preserves active shortcut")
            # Changing placement only affects subsequently created windows.
            prior = wait_until(lambda: client_size(4), "fourth client size")
            reloads = compositor_log.read_text().count("Configuration reloaded")
            write_config(valid_config + '[layout]\nnew_window = "vertical"\n')
            key("ctrl+alt+r")
            wait_until(lambda: compositor_log.read_text().count("Configuration reloaded") > reloads,
                       "placement configuration reload")
            if client_size(4) != prior:
                raise RuntimeError("Changing new-window placement rearranged existing tiles")
            key("ctrl+alt+y")
            wait_until(lambda: enters(5), "vertical placement launch focus")
            wait_until(lambda: client_size(4) and client_size(4)[0] == prior[0]
                       and client_size(4)[1] < prior[1] and client_size(5)
                       and client_size(5)[0] == prior[0], "new window uses vertical placement")
            capture("vertical-placement")
            # A hidden tab header still leaves the active window draggable out.
            prior_fifth = wait_until(lambda: client_size(5), "fifth client size")
            reloads = compositor_log.read_text().count("Configuration reloaded")
            write_config(local_config.read_text().replace("tab_height = 36", "tab_height = 0"))
            key("ctrl+alt+r")
            wait_until(lambda: compositor_log.read_text().count("Configuration reloaded") > reloads,
                       "hidden tab header reload")
            grown_fifth = wait_until(lambda: client_size(5) if client_size(5)
                                     and client_size(5)[1] > prior_fifth[1] else None,
                                     "hidden header returns space to clients")
            x = width - 28 - 6 - grown_fifth[0] // 2
            y = height - 28 - 6 - grown_fifth[1] // 2
            drag((x, y), (x, height - 28 - 2), modifiers=True, snapshot="hidden-header-tear-out")
            wait_until(lambda: client_size(5) and client_size(5)[0] == width - 2 * 28 - 2 * 6,
                       "window tears out below group with hidden tab header")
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
            return {"input_modifier": input_modifier, "launch_binding": launch_key, "clients": len(client_logs()),
                    "focus_enters": [enters(index) for index in range(len(client_logs()))], "clean_exit": returncode}
        except Exception:
            if screenshots:
                failure = screenshots / f"{directory.name}-failure"
                failure.mkdir(exist_ok=True)
                for path in [compositor_log, *client_logs()]:
                    shutil.copy2(path, failure / path.name)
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
    parser.add_argument("--config", type=Path, default=ROOT / "config.nested.toml",
                        help="default-bindings config to exercise before the remapped configuration")
    parser.add_argument("--screenshots", type=Path, help="save review screenshots (requires ImageMagick import)")
    parser.add_argument("--reference-layout-only", action="store_true",
                        help="only run weighted-column reference parity scenarios")
    parser.add_argument("--keybindings-only", action="store_true",
                        help="only test active shortcut help, modal input, and remapping")
    parser.add_argument("--interaction-only", action="store_true",
                        help="only run indexed tab insertion, group dragging, and cancellation")
    parser.add_argument("--client", action="store_true", help=argparse.SUPPRESS)
    arguments = parser.parse_args()
    if arguments.client:
        client()
    for dependency in ["alacritty", "xdotool"]:
        if not shutil.which(dependency):
            parser.error(f"missing dependency: {dependency}")
    if arguments.screenshots:
        if not shutil.which("import"):
            parser.error("--screenshots requires ImageMagick import")
        arguments.screenshots.mkdir(parents=True, exist_ok=True)
        arguments.screenshots = arguments.screenshots.resolve()
    if not os.environ.get("DISPLAY"):
        parser.error("run under xvfb-run -a to provide an isolated X server")
    if not arguments.binary.is_file():
        parser.error("build the compositor first with cargo build --locked")
    with tempfile.TemporaryDirectory(prefix="fractalwm-smoke-") as temporary:
        directory = Path(temporary)
        if arguments.keybindings_only:
            results = [smoke(arguments.binary.resolve(), config, "ctrl+alt+Return", directory / name,
                             arguments.screenshots, keybindings_only=True)
                       for name, config in [("help-nested", ROOT / "config.nested.toml"),
                                            ("help-meta", ROOT / "config.example.toml")]]
            print(json.dumps({"result": "passed", "scenarios": results}, indent=2))
            return
        if arguments.interaction_only:
            results = [smoke(arguments.binary.resolve(), config, "ctrl+alt+Return", directory / name,
                             arguments.screenshots, interaction_only=True)
                       for name, config in [("interaction-nested", ROOT / "config.nested.toml"),
                                            ("interaction-meta", ROOT / "config.example.toml")]]
            print(json.dumps({"result": "passed", "scenarios": results}, indent=2))
            return
        if arguments.reference_layout_only:
            results = [smoke(arguments.binary.resolve(), config, "ctrl+alt+Return", directory / name,
                             arguments.screenshots, reference_layout=True)
                       for name, config in [("reference-nested", ROOT / "config.nested.toml"),
                                            ("reference-meta", ROOT / "config.example.toml")]]
            print(json.dumps({"result": "passed", "scenarios": results}, indent=2))
            return
        results = [smoke(arguments.binary.resolve(), arguments.config.resolve(),
                         "ctrl+alt+Return", directory / "defaults", arguments.screenshots)]
        remapped = directory / "remapped.toml"
        remapped.write_text('[keybindings]\nlaunch = "Super+Return"\n[appearance]\nmargin = 24\ngap = 12\n')
        results.append(smoke(arguments.binary.resolve(), remapped, "super+Return", directory / "remapped", arguments.screenshots))
        results.append(smoke(arguments.binary.resolve(), ROOT / "config.example.toml",
                             "ctrl+alt+Return", directory / "meta", arguments.screenshots))
        print(json.dumps({"result": "passed", "scenarios": results, "checks": [
            "horizontal and vertical configured new-window placement", "drag-created tabs and cycling", "splits inside tabs", "hidden tabs excluded from directional focus",
            "reversible split resizing and shrinking", "size-preserving keyboard panel reordering and focus preservation",
            "framed resize excludes hidden boundaries", "live seam resizing and Escape rollback",
            "host focus-loss gesture rollback and modifier recovery",
            "fullscreen and layout restoration",
            "focus-directed keyboard zoom and shifted/keypad +/- aliases",
            "hierarchical zoom, focused framing, and view history", "maximize and overview restoration",
            "rectangle best-fit framing without contained centres and cancellation",
            "pointer-directed wheel zoom", "keyboard panel movement", "whole-view output-edge docking",
            "multi-panel rectangle framing and nested group zoom",
            "clickable tabs", "tear-out with hidden tab headers", "center docking into tabs and edge tear-out into tiles", "plain border and native titlebar dragging", "bidirectional tab reordering and drag cancellation",
            "resize and tab restoration", "remapped launch binding", "valid and invalid configuration reload",
            "clean compositor and client shutdown"]}, indent=2))


if __name__ == "__main__":
    main()
