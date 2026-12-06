"""Run with xvfb-run -a python3 tests/session_smoke.py; uses a private nested host."""
import os, pathlib, shutil, subprocess, tempfile, time
binary = pathlib.Path(__file__).resolve().parents[1] / 'target/debug/fractalwm'
with tempfile.TemporaryDirectory(prefix='fractalwm-session-') as root:
    env = dict(os.environ, XDG_RUNTIME_DIR=root, LIBGL_ALWAYS_SOFTWARE='1', RUST_LOG='fractalwm=info')
    env.pop('WAYLAND_DISPLAY', None)
    env.pop('WAYLAND_SOCKET', None)
    config = pathlib.Path(root, 'config.toml')
    config.write_text('[input]\nmodifier = "Meta"\n')
    installed = pathlib.Path(root, 'fractalwm')
    shutil.copy2(binary, installed)
    log = pathlib.Path(root, 'host.log')
    with log.open('w') as out:
        process = subprocess.Popen([str(installed), '--config', str(config), '--command', '/usr/bin/sleep', '60'], env=env, stdout=out, stderr=subprocess.STDOUT)
        try:
            def wait(predicate):
                for _ in range(100):
                    if process.poll() is not None: raise AssertionError(log.read_text())
                    result = predicate()
                    if result: return result
                    time.sleep(0.1)
                raise AssertionError(log.read_text())
            def window():
                result = subprocess.run(['xdotool', 'search', '--onlyvisible', '--name', 'FractalWM'], capture_output=True, text=True)
                return result.stdout.splitlines()[0] if result.stdout else None
            handle = wait(window)
            subprocess.run(['xdotool', 'windowsize', '--sync', handle, '600', '440'], check=True)
            subprocess.run(['xdotool', 'windowfocus', handle, 'key', '--clearmodifiers', 'super+shift+b'], check=True)
            def unavailable_notice():
                geometry = subprocess.check_output(['xdotool', 'getwindowgeometry', '--shell', handle], text=True)
                size = dict(line.split('=', 1) for line in geometry.splitlines())
                width, height = int(size['WIDTH']), int(size['HEIGHT'])
                x = width - min(560, width - 24) - 11
                pixel = subprocess.check_output(['import', '-window', handle, '-crop',
                                                 f'1x1+{x}+{height-40}', '-depth', '8', 'rgb:-'])
                return len(pixel) == 3 and all(abs(actual - expected) <= 1
                                              for actual, expected in zip(pixel, (242, 102, 89)))
            wait(unavailable_notice)
            replacement = pathlib.Path(root, 'fractalwm.next')
            shutil.copy2(binary, replacement)
            os.replace(replacement, installed)
            subprocess.run(['xdotool', 'windowfocus', handle, 'key', '--clearmodifiers', 'super+shift+r'], check=True)
            wait(lambda: log.read_text().count('Compositor listening') >= 2)
            handle = wait(window)
            subprocess.run(['xdotool', 'windowfocus', handle, 'key', '--clearmodifiers', 'super+shift+e'], check=True)
            assert process.wait(timeout=5) == 0, log.read_text()
            print('Meta+Shift+B showed unavailable feedback; Meta+Shift+R restarted the atomically upgraded host; Meta+Shift+E exited successfully')
        finally:
            if process.poll() is None:
                process.terminate()
                process.wait(timeout=5)
