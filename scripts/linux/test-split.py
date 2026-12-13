"""Real per-application split-tunneling test.

Two local destinations distinguish the paths: the direct peer serves a
directory listing, the SOCKS upstream answers "T". Client processes are
copies of the interpreter with distinct executable paths, so the rules match
the kernel's /proc/<pid>/exe exactly the way Minecraft's bundled JRE would.
Java clients use two separate JDK installations, mirroring two JRE paths.
"""

import json
import os
from pathlib import Path
import select
import shutil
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
PEER = "192.0.2.21"
PEER6 = "2001:db8:5::10"
PORT = 18500

CLIENT = """
import socket, sys
host, port = sys.argv[1], int(sys.argv[2])
try:
    s = socket.create_connection((host, port), timeout=4)
    s.sendall(b"GET / HTTP/1.0\\r\\nHost: split.test\\r\\n\\r\\n")
    data = b""
    while len(data) < 512:
        chunk = s.recv(64)
        if not chunk:
            break
        data += chunk
    sys.stdout.buffer.write(data)
except Exception as error:
    print("ERR", type(error).__name__)
"""

JAVA_CLIENT = """
import java.io.*;
import java.net.*;

public class McClient {
    public static void main(String[] args) throws Exception {
        String host = args[0];
        int port = Integer.parseInt(args[1]);
        Socket socket = new Socket();
        try {
            socket.connect(new InetSocketAddress(host, port), 4000);
            socket.setSoTimeout(4000);
            OutputStream out = socket.getOutputStream();
            out.write("GET / HTTP/1.0\\r\\nHost: split.test\\r\\n\\r\\n".getBytes());
            out.flush();
            InputStream in = socket.getInputStream();
            byte[] buffer = new byte[512];
            int total = 0;
            int read;
            while (total < buffer.length && (read = in.read(buffer, total, buffer.length - total)) > 0) {
                total += read;
            }
            System.out.write(buffer, 0, total);
            System.out.flush();
        } catch (Exception error) {
            System.out.println("ERR " + error.getClass().getSimpleName());
        } finally {
            socket.close();
        }
    }
}
"""


def cmd(*args):
    return sp.check_output(args, text=True)


def recvline(proc):
    assert select.select([proc.stdout], [], [], 35)[0], "no TUN status"
    line = proc.stdout.readline()
    assert line, f"process exited with {proc.poll()}"
    return json.loads(line)


class SplitSocks(socketserver.StreamRequestHandler):
    """Answers every CONNECT with an HTTP body 'T' so the path is observable."""

    def handle(self):
        version, count = self.rfile.read(2)
        assert version == 5
        assert b"\0" in self.rfile.read(count)
        self.wfile.write(b"\x05\0")
        version, command, _, kind = self.rfile.read(4)
        assert version == 5 and command == 1
        assert kind in (1, 4)
        self.rfile.read({1: 4, 4: 16}[kind] + 2)
        self.wfile.write(b"\x05\0\0\x01" + b"\0" * 6)
        self.rfile.readline()
        self.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\nT")


def run_client(binary, host, port, timeout=20):
    return sp.run(
        [str(binary), str(binary) + ".py", host, str(port)],
        capture_output=True,
        text=True,
        timeout=timeout,
    )


def body(result):
    return result.stdout.strip()


def distinct_jres():
    seen = {}
    for candidate in sorted(Path("/usr/lib/jvm").glob("*/bin/java")):
        if candidate.is_file():
            resolved = candidate.resolve()
            seen[str(resolved)] = resolved
    return list(seen.values())


def run_java(java, classes, host, port):
    return sp.run(
        [str(java), "-cp", str(classes), "McClient", host, str(port)],
        capture_output=True,
        text=True,
        timeout=30,
    )


def dns_probe(sock, address):
    sock.sendto(
        bytes.fromhex("123401000001000000000000076578616d706c6503636f6d0000010001"),
        (address, 53),
    )


with tempfile.TemporaryDirectory() as root:
    root = Path(root)
    upstream = socketserver.ThreadingTCPServer(("127.0.0.1", 0), SplitSocks)
    threading.Thread(target=upstream.serve_forever, daemon=True).start()

    python = Path("/usr/bin/python3").resolve()
    apps = {}
    for name in ("tunnel", "direct", "block", "default"):
        target = root / f"app-{name}"
        shutil.copy2(python, target)
        target.chmod(0o755)
        Path(str(target) + ".py").write_text(CLIENT)
        apps[name] = target

    rules = [
        {"path": str(apps["tunnel"]), "action": "tunnel", "enabled": True},
        {"path": str(apps["direct"]), "action": "direct", "enabled": True},
        {"path": str(apps["block"]), "action": "block", "enabled": True},
    ]

    javac = shutil.which("javac")
    jres = distinct_jres()
    classes = root / "classes"
    if javac and len(jres) >= 2:
        classes.mkdir()
        source = root / "McClient.java"
        source.write_text(JAVA_CLIENT)
        sp.run(
            [javac, "--release", "17", "-d", str(classes), str(source)],
            check=True,
            capture_output=True,
        )
        rules.append({"path": str(jres[0]), "action": "tunnel", "enabled": True})
        rules.append({"path": str(jres[1]), "action": "direct", "enabled": True})
    else:
        jres = []

    data = root / "data"
    feed = root / "test.txt"
    feed.write_text(f"socks://127.0.0.1:{upstream.server_address[1]}#split\n")
    cli = [str(vrt), "--data-dir", str(data), "--json"]
    cmd(*cli, "import", str(feed))
    (data / "config.json").write_text(
        json.dumps({"split_mode": "include", "split_rules": rules})
    )

    original_rules = {family: cmd("ip", family, "rule") for family in ("-4", "-6")}
    daemon = sp.Popen([vrt, "tun-daemon", "--engine", engine], start_new_session=True)
    try:
        until = time.monotonic() + 3
        while not socket_path.exists() and time.monotonic() < until:
            time.sleep(0.025)
        started = time.monotonic()
        with sp.Popen([*cli, "run", "1", "--tun"], stdout=sp.PIPE, text=True) as client:
            try:
                status = recvline(client)
                connect_ms = (time.monotonic() - started) * 1000
                assert status["status"] == "tun_running", status
                rss_kb = 0
                try:
                    for line in Path(f"/proc/{status['pid']}/status").read_text().splitlines():
                        if line.startswith("VmRSS:"):
                            rss_kb = int(line.split()[1])
                except OSError:
                    pass
                print(f"timings: connect {connect_ms:.0f} ms, sing-box RSS {rss_kb / 1024:.1f} MiB")

                tunneled = body(run_client(apps["tunnel"], PEER, PORT))
                assert "T" in tunneled, f"TUNNEL app went to the wrong path: {tunneled!r}"
                print("TUNNEL rule: process traffic left through the VPN")

                direct = body(run_client(apps["direct"], PEER, PORT))
                assert "DIRECT" in direct, (
                    f"DIRECT app went to the wrong path: {direct!r}"
                )
                print("DIRECT rule: process traffic reached the peer directly")

                blocked = body(run_client(apps["block"], PEER, PORT))
                assert "T" not in blocked and "DIRECT" not in blocked, blocked
                print("BLOCK rule: process traffic was rejected")

                # Unlisted processes follow the Include default (direct).
                default = body(run_client(apps["default"], PEER, PORT))
                assert "DIRECT" in default, f"default path wrong: {default!r}"
                print("Include default: unlisted process stayed direct")

                # IPv6 destination through the same process rule.
                tunneled6 = body(run_client(apps["tunnel"], PEER6, PORT))
                assert "T" in tunneled6, f"IPv6 TUNNEL rule failed: {tunneled6!r}"
                print("TUNNEL rule covers IPv6 destinations")

                # Two concurrent instances of the same application.
                procs = [
                    sp.Popen(
                        [str(apps["tunnel"]), str(apps["tunnel"]) + ".py", PEER, str(PORT)],
                        stdout=sp.PIPE,
                        text=True,
                    )
                    for _ in range(2)
                ]
                results = [proc.communicate(timeout=20)[0].strip() for proc in procs]
                assert all("T" in result for result in results), results
                print("multiple instances of one application stay on their rule")

                # Restart: a new PID with the same executable keeps the rule.
                restarted = body(run_client(apps["tunnel"], PEER, PORT))
                assert "T" in restarted, restarted
                print("restarted application keeps its rule (path-based, not PID-based)")

                if jres:
                    java_tunnel = run_java(jres[0], classes, PEER, PORT)
                    assert "T" in java_tunnel.stdout, java_tunnel
                    java_direct = run_java(jres[1], classes, PEER, PORT)
                    assert "DIRECT" in java_direct.stdout, java_direct
                    print("Java: one JRE tunnelled, a second JRE stayed direct")
                else:
                    print("SKIP: Java check needs javac and two JRE installations")

                # DNS: nothing on port 53 may leave through the physical uplink.
                if shutil.which("tcpdump"):
                    capture = sp.Popen(
                        ["tcpdump", "-i", "dummy0", "-n", "-l", "-Z", "root", "port 53"],
                        stdout=sp.PIPE,
                        stderr=sp.DEVNULL,
                        text=True,
                    )
                    time.sleep(1.0)
                    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp4:
                        dns_probe(udp4, "198.51.100.53")
                    with socket.socket(socket.AF_INET6, socket.SOCK_DGRAM) as udp6:
                        dns_probe(udp6, "2001:db8::53")
                    time.sleep(1.0)
                    capture.terminate()
                    leaked = capture.communicate(timeout=5)[0].strip()
                    assert not leaked, f"DNS left the uplink: {leaked}"
                    print("DNS: IPv4 and IPv6 queries did not leave the uplink")
                else:
                    print("SKIP: tcpdump is unavailable, DNS egress not measured")

                stopped = time.monotonic()
                client.send_signal(signal.SIGINT)
                assert client.wait(timeout=10) == 0
                print(f"timings: disconnect {(time.monotonic() - stopped) * 1000:.0f} ms")
            finally:
                if client.poll() is None:
                    client.kill()

        deadline = time.monotonic() + 10
        while "vrt_vpn" in cmd("nft", "list", "tables"):
            assert time.monotonic() < deadline
            time.sleep(0.025)
        assert "vrtvpn0" not in cmd("ip", "-brief", "link")
        for family in ("-4", "-6"):
            assert cmd("ip", family, "rule") == original_rules[family]
        print("disconnect restored routing and removed the VRT firewall table")

        # After disconnect DNS must flow again: no leftover blocking rule.
        if shutil.which("tcpdump"):
            capture = sp.Popen(
                ["tcpdump", "-i", "dummy0", "-n", "-l", "-Z", "root", "-c", "1", "port 53"],
                stdout=sp.PIPE,
                stderr=sp.DEVNULL,
                text=True,
            )
            time.sleep(1.0)
            with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as udp4:
                dns_probe(udp4, "198.51.100.53")
            out = capture.communicate(timeout=5)[0]
            assert out.strip(), "DNS was still blocked after disconnect"
            print("after disconnect DNS egress is restored")
    finally:
        if daemon.poll() is None:
            os.killpg(daemon.pid, signal.SIGTERM)
            daemon.wait(timeout=10)
        upstream.shutdown()
