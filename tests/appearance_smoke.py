"""Run with xvfb-run -a python3 tests/appearance_smoke.py; uses a private D-Bus and dconf session."""
import os, pathlib, subprocess, tempfile
with tempfile.TemporaryDirectory(prefix='fractalwm-appearance-') as root:
    pathlib.Path(root, 'runtime').mkdir(mode=0o700)
    env = dict(os.environ, XDG_CONFIG_HOME=root, XDG_CURRENT_DESKTOP='fractalwm', XDG_RUNTIME_DIR=root + "/runtime", XDG_DATA_HOME=root + "/data", XDG_CACHE_HOME=root + "/cache", NO_AT_BRIDGE="1")
    portal = pathlib.Path(root) / 'xdg-desktop-portal'
    portal.mkdir()
    (portal / 'fractalwm-portals.conf').write_text('[preferred]\ndefault=gtk\norg.freedesktop.impl.portal.Settings=gtk\n')
    script = '''
import subprocess, time
for setting, expected in [('prefer-dark', '1'), ('prefer-light', '2')]:
    subprocess.run(['gsettings', 'set', 'org.gnome.desktop.interface', 'color-scheme', setting], check=True)
    result = subprocess.check_output(['gdbus', 'call', '--session', '--dest', 'org.freedesktop.portal.Desktop', '--object-path', '/org/freedesktop/portal/desktop', '--method', 'org.freedesktop.portal.Settings.Read', 'org.freedesktop.appearance', 'color-scheme'], text=True)
    for attempt in range(20):
        if 'uint32 ' + expected in result: break
        time.sleep(0.1)
        result = subprocess.check_output(['gdbus', 'call', '--session', '--dest', 'org.freedesktop.portal.Desktop', '--object-path', '/org/freedesktop/portal/desktop', '--method', 'org.freedesktop.portal.Settings.Read', 'org.freedesktop.appearance', 'color-scheme'], text=True)
    assert 'uint32 ' + expected in result, result
    print(setting + ': portal returned ' + result.strip())
'''
    subprocess.run(['dbus-run-session', '--', 'python3', '-c', script], env=env, check=True, timeout=30)
