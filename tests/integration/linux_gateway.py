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
import pwd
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
    with subprocess.Popen(service_command(binary, config)) as child:
        try:
            yield child
        finally:
            child.terminate()
            try:
                child.wait(timeout=30)
            except subprocess.TimeoutExpired:
                child.kill()
                child.wait()
                raise AssertionError(f"{binary} did not shut down within 30 seconds")


def service_command(binary, config, *args):
    command = [binary, "--config", config]
    if Path(binary).name == "netgo-helper":
        # This fixture is a custom root deployment, without installing netgo.
        command += ["--allow-uid", str(os.getuid())]
    return command + list(args)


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


def gateway_routes():
    return [route for route in json.loads(checked("ip", "-j", "-N", "-4", "route", "show", "table", "all"))
            if route.get("table") == 51820 and route.get("protocol") == 248]


def gateway_rules():
    return [rule for rule in json.loads(checked("ip", "-j", "-N", "-4", "rule", "show"))
            if rule.get("priority") == 18500 and rule.get("table") == 51820 and rule.get("protocol") == 248]


def gateway_clean(ipc):
    tables = json.loads(checked("nft", "-j", "list", "tables"))["nftables"]
    assert not any(row.get("table", {}).get("family") == "inet"
                   and row["table"].get("name") == "netgo" for row in tables)
    assert not gateway_routes() and not gateway_rules()
    assert "ng0" not in dict(socket.if_nameindex()).values()
    assert not Path(ipc).exists()


def stopped_cleanup(binaries, path):
    # This is the same ownership-checked cleanup used by uninstallation.
    checked(*service_command(binaries / "netgo-helper", path, "--cleanup"))


def default_account_cleanup(binaries, path, ipc):
    try:
        account = pwd.getpwnam("netgo")
    except KeyError:
        print("SKIP: default service-account cleanup requires an installed netgo account", flush=True)
        return
    assert path.stat().st_uid == 0, "default installation keeps site.json root-owned"
    # Reproduce a stale netgo-owned socket beside the root-owned configuration.
    with socket.socket(socket.AF_UNIX) as stale:
        stale.bind(ipc)
    os.chown(ipc, account.pw_uid, account.pw_gid)
    checked(binaries / "netgo-helper", "--config", path, "--cleanup")
    assert not Path(ipc).exists()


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
    assert len(gateway_routes()) == 3 and len(gateway_rules()) == 1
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
    checked("ip", "address", "add", "192.168.50.254/24", "dev", "lan0")
    checked("ip", "link", "set", "lan0", "up")
    base = Path(__file__).resolve().parents[2] / ".cache/tests/gateway"
    base.mkdir(exist_ok=True, parents=True)
    with tempfile.TemporaryDirectory(dir=base) as folder:
        site = Path(folder) / "site"
        checked(args.bin / "netgoctl", "init", "--root", site, "--host", "127.0.0.1",
                "--lan-interface", "lan0", "--lan-cidr", "192.168.50.0/24")
        path = site / "site.json"
        config = json.loads(path.read_text())
        config["bypass"] = dict(enabled=True, gateway="192.168.50.1", dns=["1.1.1.1"], fake_ip_cidr=None)
        config["site"]["InternetDNS"] = ["1.1.1.1"]
        path.write_text(json.dumps(config))
        ipc = config["helper_socket"]
        default_account_cleanup(args.bin, path, ipc)
        Path(ipc).write_bytes(b"preserve an ordinary file")
        blocked = subprocess.run(service_command(args.bin / "netgo-helper", path), capture_output=True, text=True)
        assert blocked.returncode and "invalid_helper_socket_path" in blocked.stderr
        assert Path(ipc).read_bytes() == b"preserve an ordinary file"
        Path(ipc).unlink()
        with socket.socket(socket.AF_UNIX) as listener, socket.socket(socket.AF_UNIX) as queued:
            listener.bind(ipc)
            listener.listen(0)
            queued.settimeout(3)
            queued.connect(ipc)
            blocked = subprocess.run(service_command(args.bin / "netgo-helper", path),
                                     capture_output=True, text=True, timeout=5)
            assert blocked.returncode and "helper_already_running" in blocked.stderr
            assert Path(ipc).exists()
        Path(ipc).unlink()
        seed = site / "gateway.seed"
        original_seed = seed.read_bytes()
        seed.write_bytes(b"invalid")
        invalid = subprocess.run(service_command(args.bin / "netgo-helper", path), capture_output=True, text=True)
        assert invalid.returncode and "invalid_gateway_key" in invalid.stderr
        gateway_clean(ipc)
        seed.write_bytes(original_seed)
        checked("sysctl", "-w", "net.ipv4.ip_forward=0")
        disabled = subprocess.run(service_command(args.bin / "netgo-helper", path), capture_output=True, text=True)
        assert disabled.returncode and "sysctl -w net.ipv4.ip_forward=1" in disabled.stderr
        gateway_clean(ipc)
        # Only change this explicit prerequisite inside the fresh test namespace.
        checked("sysctl", "-w", "net.ipv4.ip_forward=1")
        with process(args.bin / "netgo-helper", path) as helper:
            gateway(ipc, helper, args.seconds)
            duplicate = subprocess.run(service_command(args.bin / "netgo-helper", path, "--cleanup"),
                                       capture_output=True, text=True)
            assert duplicate.returncode and "helper_already_running" in duplicate.stderr
        assert helper.returncode == 0, helper.returncode
        gateway_clean(ipc)
        with process(args.bin / "netgo-helper", path) as crashed:
            eventually(lambda: exchange(ipc, message("status"))["running"])
            crashed.kill()
            crashed.wait(timeout=5)
            assert Path(ipc).exists() and gateway_routes() and gateway_rules()
        stopped_cleanup(args.bin, path)
        gateway_clean(ipc)
        # SIGKILL cannot run cleanup. A restart must reclaim only this site's
        # marked state and recreate one complete policy table and rule set.
        with process(args.bin / "netgo-helper", path) as crashed:
            eventually(lambda: exchange(ipc, message("status"))["running"])
            crashed.kill()
            crashed.wait(timeout=5)
            assert gateway_routes() and gateway_rules()
        with process(args.bin / "netgo-helper", path) as helper:
            eventually(lambda: exchange(ipc, message("status"))["running"])
            assert len(gateway_routes()) == 3 and len(gateway_rules()) == 1
            with process(args.bin / "netgo-server", path):
                eventually(lambda: health(config))
                eventually(lambda: exchange(ipc, message("status"))["applied"])
            assert not exchange(ipc, message("status"))["applied"]
            if args.relay:
                paired_relay(args.bin, path, shared=False)
                paired_relay(args.bin, path, shared=True)
        assert helper.returncode == 0, helper.returncode
        gateway_clean(ipc)
        stopped_cleanup(args.bin, path)
        stopped_cleanup(args.bin, path)
        gateway_clean(ipc)
        print("OK: TUN, nftables, renew, revoke, clear, ownership lock, crash recovery, HTTPS, SIGTERM, cleanup")


if __name__ == "__main__":
    main()
