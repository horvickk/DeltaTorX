#!/usr/bin/env python3
"""Exercise the installed CLI, daemon and tray without a public network."""
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
import sys
import tempfile
import re


def fixture(role):
    if role == "curl":
        assert "--proxy" in sys.argv and "socks5h://127.0.0.1:" in " ".join(sys.argv)
        print('{"IP":"192.0.2.15","IsTor":true}')
        return
    with socket.socket() as listener:
        listener.bind(("127.0.0.1", 0))
        listener.listen()
        if role == "sing-box":
            with socket.socket() as mixed:
                mixed.bind(("127.0.0.1", json.loads(Path("route.json").read_text())["inbounds"][0]["listen_port"]))
                mixed.listen()
                while True:
                    mixed.accept()[0].close()
        root = Path(sys.argv[2]).parent
        (root / "control.cookie").write_bytes(b"X" * 32)
        (root / "control.port").write_text(f"PORT=127.0.0.1:{listener.getsockname()[1]}\n")
        with listener.accept()[0] as conn:
            for cmd in conn.makefile("rb"):
                if b"bootstrap-phase" in cmd:
                    result = "status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS=100"
                elif b"net/listeners/socks" in cmd:
                    result = f'net/listeners/socks="127.0.0.1:{listener.getsockname()[1]}"'
                elif b"traffic/read" in cmd:
                    result = "traffic/read=100"
                elif b"ip-to-country" in cmd:
                    result = "ip-to-country/192.0.2.15=de"
                else:
                    result = "OK"
                conn.sendall(f"250 {result}\r\n".encode())
                if b"SHUTDOWN" in cmd:
                    break


def main(root):
    cli = root / "deltatorx-cli"
    shutil.copy2("target/release/deltatorx-cli", cli)
    for name in ("curl", "engines/tor/tor", "engines/sing-box"):
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(__file__, path)
        path.chmod(0o755)
    state = root / "DeltaTorX"
    state.mkdir(mode=0o700)
    env = dict(os.environ, XDG_STATE_HOME=str(root), XDG_CONFIG_HOME=str(root), PATH=f"{root}:{os.environ['PATH']}")
    with socket.socket() as s:
        s.bind(("127.0.0.1", 0))
        port = s.getsockname()[1]
    settings = state / "settings.json"
    settings.write_text(json.dumps(dict(mode="Socks", port=port, transport="Direct", bridge_updates=False, updates=False)))

    def run(*args, keys=""):
        result = subprocess.run([cli, *args], input=keys, text=True, capture_output=True, timeout=20, env=env)
        print(result.stdout, result.stderr)
        assert not result.returncode
        return result.stdout

    try:
        assert "Отключено" in run("--status")
        assert not (state / "session.sock").exists()
        assert "Подключено" in run(keys="1\n5\n0\n2\n")
        assert not json.loads(settings.read_text())["economy"]
        assert state.stat().st_mode & 0o077 == 0
        assert "192.0.2.15" in run("--status")
        if "DBUS_SESSION_BUS_ADDRESS" in env:
            def dbus(dest, path, method, *args):
                return subprocess.check_output(["gdbus", "call", "--session", "--dest", dest,
                                                "--object-path", path, "--method", method, *args], text=True)
            names = dbus("org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus.ListNames")
            items = re.findall(r"org.kde.StatusNotifierItem-[0-9]+-[0-9]+", names)
            assert len(items) == 1
            title = dbus(items[0], "/StatusNotifierItem", "org.freedesktop.DBus.Properties.Get",
                         "org.kde.StatusNotifierItem", "Title")
            assert "DeltaTorX" in title and "Online" in title, title
        assert "Подключено" in run("--on")
        assert "Отключено" in run(keys="2\n")
        assert "Подключено" in run("--on")
        run("--off")
        run("--off")
        assert "Отключено" in run("--status")
    finally:
        run("--quit")
    assert not (state / "session.sock").exists()
    print("CLI lifecycle, detach, settings and reconnect passed")


if __name__ == "__main__":
    exe = Path(__file__).name
    if exe in {"sing-box", "tor", "curl"}:
        fixture(exe)
    else:
        with tempfile.TemporaryDirectory() as tmp:
            main(Path(tmp))
