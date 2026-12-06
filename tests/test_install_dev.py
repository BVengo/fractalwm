"""Installer regression tests; no compositor, GPU, or system installation needed."""
import importlib.util
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch


spec = importlib.util.spec_from_file_location(
    "install_dev", Path(__file__).resolve().parents[1] / "scripts/install-dev.py"
)
installer = importlib.util.module_from_spec(spec)
spec.loader.exec_module(installer)


class SessionEntryTests(unittest.TestCase):
    def test_session_launches_with_sddm_argument_expansion(self):
        with tempfile.TemporaryDirectory(prefix="fractalwm-install-") as directory:
            root = Path(directory) / "source"
            binary = root / "target/debug/fractalwm"
            binary.parent.mkdir(parents=True)
            binary.write_text('#!/bin/sh\nprintf "%s\\n" "$@"\n')
            prefix = Path(directory) / "local"
            with patch.object(installer, "ROOT", root), patch.object(
                sys, "argv", ["install-dev.py", "--skip-build", "--prefix", str(prefix)]
            ):
                installer.main()
            entry = (prefix / "share/wayland-sessions/fractalwm-dev.desktop").read_text()
            self.assertIn("DesktopNames=fractalwm", entry)
            portal = (prefix / "share/xdg-desktop-portal/fractalwm-portals.conf").read_text()
            self.assertIn("org.freedesktop.impl.portal.Settings=gtk", portal)
            command = next(line.removeprefix("Exec=") for line in entry.splitlines()
                           if line.startswith("Exec="))
            # SDDM passes the entire Exec string as one argument to its session
            # script, which expands it with `exec $@` rather than reparsing quotes.
            result = subprocess.run(
                ["/bin/sh", "-c", "exec $@", "wayland-session", command],
                capture_output=True, text=True, check=True,
            )
            self.assertEqual(result.stdout.splitlines(),
                             ["--dev", str(root), "--backend", "native"])


if __name__ == "__main__":
    unittest.main()
