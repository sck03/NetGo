"""Build netgo-service and run as root under unshare -n on Linux."""
import argparse
import base64
import contextlib
import datetime as dt
import http.client
import ipaddress
import json
import os
from pathlib import Path
import socket
import ssl
import statistics
import subprocess
import tempfile
import time


def checked(*args):
    return subprocess.check_output(args, text=True)


def eventually(op, timeout=12):
    until = time.monotonic() + timeout
    while True:
        try:
            if result := op():
                return result
        except (ConnectionRefusedError, ConnectionResetError, FileNotFoundError,
                ssl.SSLEOFError, http.client.RemoteDisconnected):
            pass
        if time.monotonic() >= until:
            raise TimeoutError("gateway or control service did not become ready")
        time.sleep(.1)


@contextlib.contextmanager
def process(binary, config):
    with subprocess.Popen([binary, "--config", config]) as child:
        try:
            yield child
        finally:
            child.terminate()
            try:
                child.wait(timeout=6)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()


def message(op, **kwargs):
    return json.dumps({"operation": op, **kwargs}, separators=(",", ":")).encode() + b"\n"


def exchange(ipc, request):
    with socket.socket(socket.AF_UNIX) as conn:
        conn.settimeout(5)
        conn.connect(ipc)
        conn.sendall(request)
        with conn.makefile("rb") as response:
            result = json.loads(response.readline(4096))
    assert result["ok"], result
    return result


def generate(count):
    rules = [dict(cidr=f"192.168.50.{i}/32", protocol="tcp", ports=[443]) for i in range(1, 11)]
    ips = [str(ipaddress.IPv4Address("100.96.0.2") + i) for i in range(count)]
    peers = [dict(id=f"node-{i}", public_key=base64.b64encode(os.urandom(32)).decode(),
                  ip=ip, endpoints=["127.0.0.1:28000"]) for i, ip in enumerate(ips)]
    leases = [dict(ip=ip, rules=list(range(len(rules)))) for ip in ips]
    return dict(peers=peers, rules=rules, leases=leases, remote_routes=[])


def renew(policy, revision):
    deadline = (dt.datetime.now(dt.timezone.utc) + dt.timedelta(seconds=30)).isoformat()
    for lease in policy["leases"]:
        lease["expires_at"] = deadline
    return message("apply", policy=dict(policy, revision=revision))


def rss(pid):
    status = Path(f"/proc/{pid}/status").read_text()
    return int(status.split("VmRSS:", 1)[1].split()[0])


def gateway(ipc, helper, seconds):
    policy = generate(400)
    eventually(lambda: exchange(ipc, message("status"))["running"])
    assert "100.96.0.1" in checked("ip", "addr", "show", "dev", "ng0")
    snapshot = lambda: checked("nft", "-a", "list", "table", "inet", "netgo")
    request = renew(policy, 1)
    start = time.monotonic()
    assert exchange(ipc, request)["applied"]
    elapsed = time.monotonic() - start
    table = snapshot()
    assert "100.96.0.2 " in table and "192.168.50.10" in table
    print(f"leases=400 rules=10 peers=400 bytes={len(request)} first_ms={elapsed*1000:.1f}", flush=True)
    initial = rss(helper.pid)
    times = []
    until = time.monotonic() + seconds
    while True:
        rev = 2 + len(times)
        request = renew(policy, rev)
        start = time.monotonic()
        result = exchange(ipc, request)
        times.append((time.monotonic() - start) * 1000)
        assert result["applied"] and result["revision"] == rev and result["running"], result
        if time.monotonic() > until:
            break
        time.sleep(.5)
    stable = snapshot()
    handles = lambda text: [line for line in text.splitlines() if "dport" in line]
    assert handles(table) == handles(stable) and "100.96.0.2 " in stable
    print(f"renewals={len(times)} median_ms={statistics.median(times):.1f} "
          f"max_ms={max(times):.1f} rss_KiB={initial}->{rss(helper.pid)}", flush=True)
    # A changed policy must remove permissions immediately, without waiting for TTL.
    policy["leases"].pop(0)
    policy["peers"].pop(0)
    assert exchange(ipc, renew(policy, rev + 1))["applied"]
    assert "100.96.0.2 " not in snapshot()
    assert not exchange(ipc, message("clear"))["applied"]
    assert "192.168.50.10" not in snapshot()


def health(config, port=10443):
    tls = ssl.create_default_context(cafile=config["tls_certificate"])
    conn = http.client.HTTPSConnection("127.0.0.1", port, context=tls, timeout=3)
    try:
        version = config["site"]["Protocol"]
        conn.request("GET", f"/netgo/v{version}/health")
        response = conn.getresponse()
        data = json.load(response)
        assert response.status == 200 and data["protocol"] == version
        assert data["site_id"] == config["site"]["ID"]
        return True
    finally:
        conn.close()


def fragmented_handshake(cafile, offer, expected):
    """Send one ClientHello in two TLS records and verify which peer answers."""
    tls = ssl.create_default_context(cafile=cafile)
    tls.set_alpn_protocols([offer])
    incoming, outgoing = ssl.MemoryBIO(), ssl.MemoryBIO()
    client = tls.wrap_bio(incoming, outgoing, server_hostname="127.0.0.1")
    with contextlib.suppress(ssl.SSLWantReadError):
        client.do_handshake()
    hello = outgoing.read()
    end = 5 + int.from_bytes(hello[3:5])
    assert hello[0] == 22 and 32 < end <= len(hello)
    with socket.create_connection(("127.0.0.1", 443), timeout=3) as conn:
        for part in [hello[5:32], hello[32:end]]:
            conn.sendall(hello[:3] + len(part).to_bytes(2) + part)
        conn.sendall(hello[end:])
        while True:
            try:
                client.do_handshake()
                conn.sendall(outgoing.read())
                break
            except ssl.SSLWantReadError:
                conn.sendall(outgoing.read())
                data = conn.recv(16384)
                assert data, "peer closed during fragmented handshake"
                incoming.write(data)
        assert client.selected_alpn_protocol() == expected


def paired_relay(binaries, path, shared):
    root = path.parent.parent
    package = root / f"pair-{shared}.zip"
    vps = root / "vps"
    cli = binaries / "netgoctl"
    checked(cli, "--config", path, "pair", "--host", "127.0.0.1", "--output", package,
            *(["--shared443"] if shared else []))
    checked(cli, "import-vps", "--input", package, "--root", vps)
    config = json.loads(path.read_text())
    tls = ssl.create_default_context(cafile=vps / "tls.crt")
    protocol = "ng-wg-relay-v1"
    tls.set_alpn_protocols([protocol])
    with process(binaries / "netgo-relay", vps / "relay.json"), process(binaries / "netgo-server", path):
        eventually(lambda: health(config))
        eventually(lambda: health(config, 443 if shared else 24443))
        with socket.create_connection(("127.0.0.1", 443 if shared else 28443), timeout=3) as conn:
            with tls.wrap_socket(conn, server_hostname="127.0.0.1") as secure:
                assert secure.selected_alpn_protocol() == protocol
        if shared:
            fragmented_handshake(vps / "tls.crt", protocol, protocol)
            fragmented_handshake(config["tls_certificate"], protocol + "-other", None)
    print(f"OK: pair, import, forwarded HTTPS, relay ALPN, shared443={shared}", flush=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin", type=Path, default=Path(os.environ.get("CARGO_TARGET_DIR", "target")) / "debug")
    parser.add_argument("--seconds", type=int, default=5)
    parser.add_argument("--relay", action="store_true")
    args = parser.parse_args()
    if os.geteuid() or os.path.samefile("/proc/self/ns/net", "/proc/1/ns/net") or socket.if_nameindex() != [(1, "lo")]:
        raise SystemExit("Use unshare -n as root with a fresh network namespace")
    checked("ip", "link", "set", "lo", "up")
    checked("ip", "link", "add", "lan0", "type", "dummy")
    checked("ip", "link", "set", "lan0", "up")
    base = Path(__file__).resolve().parents[2] / ".cache/tests/gateway"
    base.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=base) as folder:
        site = Path(folder) / "site"
        checked(args.bin / "netgoctl", "init", "--root", site, "--host", "127.0.0.1",
                "--lan-interface", "lan0", "--lan-cidr", "192.168.50.0/24")
        path = site / "site.json"
        config = json.loads(path.read_text())
        ipc = config["helper_socket"]
        with process(args.bin / "netgo-helper", path) as helper:
            gateway(ipc, helper, args.seconds)
        # Restart to remove the synthetic revision before testing the real service.
        with process(args.bin / "netgo-helper", path):
            eventually(lambda: exchange(ipc, message("status"))["running"])
            with process(args.bin / "netgo-server", path):
                eventually(lambda: health(config))
                eventually(lambda: exchange(ipc, message("status"))["applied"])
            assert not exchange(ipc, message("status"))["applied"]
            if args.relay:
                paired_relay(args.bin, path, shared=False)
                paired_relay(args.bin, path, shared=True)
        print("OK: TUN, nftables, renew, revoke, clear, restart, HTTPS, shutdown")


if __name__ == "__main__":
    main()
