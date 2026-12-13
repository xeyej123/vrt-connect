import http.client
import json
from pathlib import Path
import os
import select
import signal
import socket
import socketserver
import subprocess as sp
import sys
import tempfile
import threading
import time

vrt, engine = [Path(p).resolve(strict=True) for p in sys.argv[1:]]
socket_path = Path("/run/vrt-tunnel/control.sock")
doh = threading.Event()

def cmd(*args):
    return sp.check_output(args, text=True)

def recvline(proc):
    assert select.select([proc.stdout], [], [], 35)[0], "no TUN status"
    line = proc.stdout.readline()
    assert line, f"process exited with {proc.poll()}"
    return json.loads(line)


def recv_exact(sock, size):
    data = b""
    while len(data) < size:
        chunk = sock.recv(size - len(data))
        if not chunk:
            break
        data += chunk
    return data

class EchoSocks(socketserver.StreamRequestHandler):
    def handle(self):
        version, count = self.rfile.read(2)
        assert version == 5
        assert b"\0" in self.rfile.read(count)
        self.wfile.write(b"\x05\0")
        version, command, _, kind = self.rfile.read(4)
        assert version == 5 and command in (1, 3)
        assert kind in (1, 4)
        destination = self.rfile.read({1: 4, 4: 16}[kind] + 2)
        if destination == socket.inet_aton("1.1.1.1") + (443).to_bytes(2, "big"):
            doh.set()
            return
        if command == 3:
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as relay:
                relay.bind(("127.0.0.1", 0))
                port = relay.getsockname()[1]
                self.wfile.write(b"\x05\0\0\x01" + socket.inet_aton("127.0.0.1") + port.to_bytes(2, "big"))
                relay.settimeout(4)
                packet, client = relay.recvfrom(1024)
                relay.sendto(packet, client)
            return
        self.wfile.write(b"\x05\0\0\x01" + b"\0" * 6)
        if destination[-2:] == (18500).to_bytes(2, "big"):
            self.rfile.readline()
            self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nT")
        else:
            self.wfile.write(self.rfile.read(9))

with tempfile.TemporaryDirectory() as root, socketserver.ThreadingTCPServer(("127.0.0.1", 0), EchoSocks) as upstream:
    threading.Thread(target=upstream.serve_forever, daemon=True).start()
    data = Path(root) / "data"
    feed = Path(root) / "test.txt"
    feed.write_text(f"socks://127.0.0.1:{upstream.server_address[1]}#Test\n")
    cli = [str(vrt), "--data-dir", str(data), "--json"]
    cmd(*cli, "import", str(feed))
    for attempt in range(50):
        try:
            with socket.create_connection(("192.0.2.21", 18500), timeout=.1):
                break
        except OSError:
            time.sleep(.05)
    else:
        raise AssertionError("direct uplink fixture is not listening")
    original_rules = {family: cmd("ip", family, "rule") for family in ("-4", "-6")}
    cmd("nft", "add", "table", "inet", "test_foreign")
    daemon = sp.Popen([vrt, "tun-daemon", "--engine", engine], start_new_session=True)
    try:
        until = time.monotonic() + 3
        while not socket_path.exists() and time.monotonic() < until:
            time.sleep(.025)
        for failure in ("none", "domains", "vpn-conflict", "core", "client", "daemon"):
            policy = {
                "enabled": failure == "domains",
                "geoip_ru": True,
                "geosite_ru": True,
                "exceptions": [
                    {"suffix": "tunnel.test.ru", "action": "tunnel"},
                    {"suffix": "block.test.ru", "action": "block"},
                ],
            }
            (data / "config.json").write_text(json.dumps({"tun_mtu": 1420, "domain_routing": policy}))
            if failure == "vpn-conflict":
                cmd("ip", "tuntap", "add", "dev", "other-vpn", "mode", "tun")
                cmd("ip", "link", "set", "other-vpn", "up")
                failure_result = sp.run([*cli, "run", "1", "--tun"], capture_output=True, timeout=10)
                assert failure_result.returncode != 0
                assert "vrt_vpn" not in cmd("nft", "list", "tables")
                cmd("ip", "tuntap", "del", "dev", "other-vpn", "mode", "tun")
                print("existing foreign TUN refused before creating VRT rules")
                continue
            with sp.Popen([*cli, "run", "1", "--tun"], stdout=sp.PIPE, text=True) as client:
                try:
                    status = recvline(client)
                    assert status["status"] == "tun_running", status
                    for family, addr in (("-4", "198.51.100.10"), ("-6", "2001:db8:5::10")):
                        assert "vrtvpn0" in cmd("ip", family, "route", "get", addr)
                        assert "dummy0" in cmd("ip", family, "route", "get", addr, "mark", "0x565254")
                        with socket.create_connection((addr, 18443), timeout=3) as sock:
                            sock.sendall(b"hello-tun")
                            assert recv_exact(sock, 9) == b"hello-tun"
                        af = socket.AF_INET if family == "-4" else socket.AF_INET6
                        with socket.socket(af, socket.SOCK_DGRAM) as sock:
                            sock.settimeout(3)
                            sock.sendto(b"hello-udp-tun", (addr, 18444))
                            assert sock.recv(32) == b"hello-udp-tun"
                    if failure == "domains":
                        for host, result in (("test.ru", b"DIRECT"),
                                             ("test.xn--p1ai", b"DIRECT"),
                                             ("test.su", b"DIRECT"),
                                             ("tunnel.test.ru", b"T"),
                                             ("block.test.ru", None)):
                            try:
                                with socket.create_connection(("192.0.2.21", 18500), timeout=3) as sock:
                                    sock.sendall(f"GET / HTTP/1.0\r\nHost: {host}\r\n\r\n".encode())
                                    reply = http.client.HTTPResponse(sock)
                                    reply.begin()
                                    response = reply.read()
                            except (ConnectionResetError, http.client.RemoteDisconnected):
                                response = b""
                            except TimeoutError as error:
                                raise AssertionError(f"domain route for {host} timed out") from error
                            assert (not response if result is None else result in response), (host, response)
                        print("split domain: DIRECT through peer, TUNNEL through SOCKS, BLOCK rejected")
                    if failure == "none":
                        link = json.loads(cmd("ip", "-j", "-d", "link", "show", "vrtvpn0"))[0]
                        assert link["mtu"] == 1420, link
                        print("MTU 1420 from settings applied to vrtvpn0")
                        with socket.create_connection(("10.20.30.21", 18500), timeout=3) as lan:
                            lan.sendall(b"GET / HTTP/1.0\r\nHost: lan\r\n\r\n")
                            reply = http.client.HTTPResponse(lan)
                            reply.begin()
                            body = reply.read()
                            assert b"DIRECT" in body, body[:120]
                        print("private destination stayed direct (LAN reachable)")
                        with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as stub:
                            query = bytes.fromhex("123401000001000000000000076578616d706c6503636f6d0000010001")
                            stub.sendto(query, ("127.0.0.53", 53))
                        assert doh.wait(5), "stub DNS did not yield a tunneled DoH connection"
                        print("stub DNS intercepted and redirected to DoH through the SOCKS upstream")
                    if failure == "core":
                        os.kill(status["pid"], signal.SIGKILL)
                        assert client.wait(timeout=10) != 0
                    elif failure == "client":
                        client.kill()
                        client.wait(timeout=10)
                    elif failure == "daemon":
                        # Simulate systemd stopping the cgroup, then calling ExecStopPost.
                        os.killpg(daemon.pid, signal.SIGKILL)
                        daemon.wait(timeout=10)
                        assert client.wait(timeout=10) != 0
                        cmd(str(vrt), "tun-recover")
                        cmd(str(vrt), "tun-recover")
                    else:
                        client.send_signal(signal.SIGINT)
                        assert client.wait(timeout=10) == 0
                    deadline = time.monotonic() + 10
                    while "vrt_vpn" in cmd("nft", "list", "tables"):
                        assert time.monotonic() < deadline
                        time.sleep(.025)
                    assert "vrtvpn0" not in cmd("ip", "-brief", "link")
                    for family in ("-4", "-6"):
                        assert cmd("ip", family, "rule") == original_rules[family], cmd("ip", family, "-j", "rule")
                        assert "dummy0" in cmd("ip", family, "route", "get",
                            "198.51.100.10" if family == "-4" else "2001:db8:5::10")
                    assert "inet test_foreign" in cmd("nft", "list", "tables")
                    print(f"{failure}: restored routing; foreign nftables table preserved")
                finally:
                    if client.poll() is None:
                        client.kill()
    finally:
        if daemon.poll() is None:
            os.killpg(daemon.pid, signal.SIGTERM)
            daemon.wait(timeout=10)
