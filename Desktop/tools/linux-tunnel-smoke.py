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


def check_tcp(backend):
    dest = ("198.51.100.1", 443)
    with socket.socket() as flow:
        flow.setblocking(False)
        flow.connect_ex(dest)
        flow.settimeout(5)
        backend.settimeout(5)
        with backend.accept()[0] as peer, peer.makefile("rb") as stream:
            peer.settimeout(5)
            version, count = stream.read(2)
            assert version == 5 and 0 in stream.read(count)
            peer.sendall(b"\x05\x00")
            assert stream.read(10) == b"\x05\x01\x00\x01" + socket.inet_aton(dest[0]) + dest[1].to_bytes(2, "big")
            peer.sendall(b"\x05\x00\x00\x01" + bytes(6) + b"X")
            assert flow.recv(1) == b"X"
            flow.sendall(b"Y")
            assert stream.read(1) == b"Y"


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
            check_tcp(backend)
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
    run("nft", "add", "table", "inet", "host_filter")
    run("nft", "add", "chain", "inet", "host_filter", "input",
        "{ type filter hook input priority filter; policy drop; }")
    run("nft", "add", "rule", "inet", "host_filter", "input", "iifname", "lo", "accept")
    run("nft", "add", "rule", "inet", "host_filter", "input", "ct", "state", "established,related", "accept")
    run("ip", "link", "add", "vpn0", "type", "dummy")
    run("ip", "address", "add", "198.18.0.1/30", "dev", "vpn0")
    run("ip", "link", "set", "vpn0", "up")
    run("ip", "route", "add", "default", "via", "198.18.0.2", "dev", "vpn0", "table", "2022")
    run("ip", "rule", "add", "priority", "9000", "lookup", "2022")
    rules = subprocess.check_output(["ip", "rule", "show"])
    routes = subprocess.check_output(["ip", "route", "show", "table", "2022"])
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
            assert subprocess.check_output(["ip", "rule", "show"]) == rules
            assert subprocess.check_output(["ip", "route", "show", "table", "2022"]) == routes
    print("Both full tunnel profiles, blocked state and cleanup passed.")
