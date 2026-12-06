"""Run with xvfb-run -a python3 tests/decoration_smoke.py; uses a private nested host."""
import os, pathlib, re, subprocess, tempfile, time
binary = pathlib.Path(__file__).resolve().parents[1] / 'target/debug/fractalwm'
with tempfile.TemporaryDirectory(prefix='fractalwm-session-') as root:
    env = dict(os.environ, XDG_RUNTIME_DIR=root, LIBGL_ALWAYS_SOFTWARE='1', RUST_LOG='fractalwm=info', WAYLAND_DEBUG='1')
    env.pop('WAYLAND_DISPLAY', None)
    env.pop('WAYLAND_SOCKET', None)
    config = pathlib.Path(root, 'config.toml')
    config.write_text('[input]\nmodifier = "Meta"\n')
    log = pathlib.Path(root, 'host.log')
    with log.open('w') as out:
        process = subprocess.Popen([str(binary), '--config', str(config), '--command', 'alacritty', '--config-file', '/dev/null', '--title', 'Decoration test', '-e', '/usr/bin/sleep', '60'], env=env, stdout=out, stderr=subprocess.STDOUT)
        try:
            def wait(predicate):
                for _ in range(100):
                    if process.poll() is not None: raise AssertionError(log.read_text())
                    result = predicate()
                    if result: return result
                    time.sleep(0.1)
                raise AssertionError(log.read_text())
            def window():
                result = subprocess.run(['xdotool', 'search', '--name', 'FractalWM'], capture_output=True, text=True)
                return result.stdout.splitlines()[0] if result.stdout else None
            handle = wait(window)
            wait(lambda: re.search(r'zxdg_toplevel_decoration_v1[^\n]*\.configure\(2\)', log.read_text()))
            subprocess.run(['xdotool', 'windowfocus', handle, 'key', '--clearmodifiers', 'super+shift+r'], check=True)
            wait(lambda: log.read_text().count('Compositor listening') >= 2)
            handle = wait(window)
            subprocess.run(['xdotool', 'windowfocus', handle, 'key', '--clearmodifiers', 'super+shift+e'], check=True)
            assert process.wait(timeout=5) == 0, log.read_text()
            print('Alacritty negotiated server-side decorations; restart and exit passed')
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)
