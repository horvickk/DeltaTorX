"""Run only inside the CI job's disposable, offline Linux network namespace."""
import json
from pathlib import Path
import shutil
import socket
import subprocess
import tempfile
import time


def run(*args):
    subprocess.run(args, check=True)


def check_worker(binary, kill_switch):
    # The helper receives a validated profile on its inherited control stream.
    with socket.socket() as backend, socket.socket() as client:
        backend.bind(("127.0.0.1", 0))
        backend.listen()
        client.bind(("127.0.0.1", 0))
        port = client.getsockname()[1]
        client.close()
        cfg = {"mode": "Tunnel", "port": port, "kill_switch": kill_switch}
        body = json.dumps([backend.getsockname()[1], cfg]).encode()
        with subprocess.Popen([binary, "--tunnel-worker"], stdin=subprocess.PIPE, stdout=subprocess.PIPE) as helper:
            assert helper.stdout.read(1) == bytes([0])
            helper.stdin.write(len(body).to_bytes(4, "little") + body)
            helper.stdin.flush()
            assert helper.stdout.read(1) == bytes([1])
            run("ip", "link", "show", "DeltaTorX")
            if kill_switch:
                run("nft", "list", "table", "inet", "deltatorx")
                # Simulate the blocked state. The route stops and the firewall stays.
                helper.stdin.write(bytes([2]))
                helper.stdin.flush()
                for _ in range(60):
                    if "DeltaTorX" not in dict(socket.if_nameindex()).values():
                        break
                    time.sleep(0.1)
                assert "DeltaTorX" not in dict(socket.if_nameindex()).values()
                run("nft", "list", "table", "inet", "deltatorx")
            helper.stdin.write(bytes([1]))
            helper.stdin.flush()
            assert helper.wait(timeout=10) == 0
    assert "DeltaTorX" not in dict(socket.if_nameindex()).values()
    assert "deltatorx" not in subprocess.check_output(["nft", "list", "tables"], text=True)


if __name__ == "__main__":
    assert set(dict(socket.if_nameindex()).values()) == {"lo"}, "requires a fresh network namespace"
    run("ip", "link", "set", "lo", "up")
    run("ip", "link", "add", "dummy0", "type", "dummy")
    run("ip", "address", "add", "192.0.2.1/24", "dev", "dummy0")
    run("ip", "link", "set", "dummy0", "up")
    run("ip", "route", "add", "default", "via", "192.0.2.2")
    # Use the same ownership and mode guarantees as install.sh --system.
    # Hosted runners can make /opt group-writable.
    with tempfile.TemporaryDirectory(dir="/root") as directory:
        root = Path(directory)
        (root / "engines").mkdir(mode=0o755)
        for name in ("deltatorx-cli", "engines/sing-box"):
            shutil.copyfile(Path("dist/DeltaTorX") / name, root / name)
            (root / name).chmod(0o755)
        for enabled in (False, True):
            check_worker(root / "deltatorx-cli", enabled)
    print("Both full tunnel profiles, blocked state and cleanup passed.")
