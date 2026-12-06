#!/usr/bin/env python3
"""Install the stable compositor host and a launcher tied to this source checkout."""
import argparse
import os
from pathlib import Path
import re
import shlex
import shutil
import subprocess
import tempfile

ROOT = Path(__file__).resolve().parents[1]


def atomic_install(destination, *, source=None, text=None, mode):
    destination.parent.mkdir(parents=True, exist_ok=True)
    descriptor, temporary = tempfile.mkstemp(prefix=f".{destination.name}.", dir=destination.parent)
    try:
        with os.fdopen(descriptor, "wb") as output:
            if source is not None:
                with source.open("rb") as input_file:
                    shutil.copyfileobj(input_file, output)
            else:
                output.write(text.encode())
        os.chmod(temporary, mode)
        os.replace(temporary, destination)
    finally:
        if os.path.exists(temporary):
            os.unlink(temporary)


def desktop_quote(value):
    # Desktop Entry Exec quoting is distinct from shell quoting.
    # SDDM's wayland-session uses `exec $@`, so unnecessary quotes become
    # literal filename characters. Keep ordinary executable paths unquoted.
    if re.fullmatch(r"[A-Za-z0-9_./-]+", str(value)):
        return str(value)
    value = str(value).replace("%", "%%")
    for character in ['\\', '"', '`', '$']:
        value = value.replace(character, '\\' + character)
    return '"' + value + '"'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--prefix", type=Path, default=Path.home() / ".local")
    parser.add_argument("--skip-build", action="store_true", help="use an already built debug host")
    arguments = parser.parse_args()
    prefix = arguments.prefix.expanduser().resolve()
    if any(character in str(prefix) + str(ROOT) for character in ['\n', '\r']):
        parser.error("installation and source paths must not contain newlines")
    if not arguments.skip_build:
        subprocess.run(["cargo", "build", "--workspace", "--locked"], cwd=ROOT, check=True)
    binary = ROOT / "target/debug/fractalwm"
    if not binary.is_file():
        parser.error("build the host first with cargo build --workspace --locked")
    host = prefix / "bin/fractalwm"
    launcher = prefix / "bin/fractalwm-dev"
    atomic_install(host, source=binary, mode=0o755)
    atomic_install(launcher, text=f'#!/bin/sh\nexec {shlex.quote(str(host))} --dev {shlex.quote(str(ROOT))} "$@"\n', mode=0o755)
    session = prefix / "share/wayland-sessions/fractalwm-dev.desktop"
    atomic_install(session, mode=0o644, text=f"""[Desktop Entry]
Name=FractalWM (Development)
Comment=Native FractalWM with live layout policy reload
Exec={desktop_quote(launcher)} --backend native
Type=Application
DesktopNames=fractalwm
""")
    portal = prefix / "share/xdg-desktop-portal/fractalwm-portals.conf"
    atomic_install(portal, mode=0o644, text="""[preferred]
default=gtk
org.freedesktop.impl.portal.Settings=gtk
""")
    print(f"Installed host: {host}")
    print(f"Development launcher: {launcher}")
    print(f"Native from a local VT: {shlex.quote(str(launcher))} --backend native")
    print(f"Nested: {shlex.quote(str(launcher))} --backend nested --config {shlex.quote(str(ROOT / 'config.nested.toml'))}")
    print("To register with a system display manager:")
    print(f"sudo install -Dm644 {shlex.quote(str(session))} /usr/share/wayland-sessions/fractalwm-dev.desktop")


if __name__ == "__main__":
    main()
