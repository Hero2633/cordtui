"""Run the real daemon and client with an isolated loopback-only profile."""
import http.server
import json
import os
from pathlib import Path
import re
import socket
import subprocess
import tempfile
import threading
import time


class Probe(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        self.server.hits += 1
        self.send_response(204 if self.path == "/check" else 404)
        self.end_headers()

    def log_message(self, *args):
        pass


def clean_env(root):
    return {
        "PATH": os.environ["PATH"],
        "HOME": str(root),
        "XDG_CONFIG_HOME": str(root / "preferences"),
        "XDG_STATE_HOME": str(root / "local"),
        "LANG": "C.UTF-8",
    }


def command(root, *args, timeout=20):
    result = subprocess.run(args, stdin=subprocess.DEVNULL, capture_output=True,
                            cwd=root, env=clean_env(root), timeout=timeout, check=True)
    return result.stdout.decode().strip()


def exercise(bin_dir, kernel, tag):
    with tempfile.TemporaryDirectory(prefix="cordtui-probe-") as work:
        root = Path(work)
        client, daemon = bin_dir / "cordtui", bin_dir / "cordd"
        version = command(root, client, "--version").removeprefix("cordtui ")
        if not re.fullmatch(r"\d+\.\d+\.\d+", version) or command(root, daemon, "--version") != f"cordd {version}":
            raise ValueError("mismatched pair")
        reported = command(root, kernel, "--version").split()[-1].lstrip("v")
        if reported not in (tag.lstrip("v"), tag.lstrip("v").split("+")[0]):
            raise ValueError("kernel version mismatch")

        with socket.socket() as sock:
            sock.bind(("127.0.0.1", 0))
            port = sock.getsockname()[1]
        config = root / "sample.yaml"
        config.write_text(f"""mixed-port: {port}
allow-lan: false
mode: rule
tun: {{enable: false}}
dns: {{enable: false}}
proxy-groups:
  - {{name: Local, type: select, proxies: [REJECT, DIRECT]}}
rules:
  - MATCH,Local
""")
        command(root, kernel, "-t", "-c", config)
        ctl = root / "ctl.sock"

        def cli(*args):
            return command(root, client, "--socket", ctl, *args)

        def status(ready=False):
            deadline = time.monotonic() + 25
            while time.monotonic() < deadline:
                if process.poll() is not None:
                    raise RuntimeError("daemon exited")
                try:
                    data = json.loads(cli("status", "--json"))
                    if data["engine_state"] == "running" and (not ready or data["mixed_port"] == port):
                        return data
                except subprocess.CalledProcessError:
                    pass
                time.sleep(0.2)
            raise TimeoutError("daemon not ready")

        for attempt in range(2):
            process = subprocess.Popen(
                [daemon, "--socket", ctl, "--config-dir", root / "config",
                 "--state-dir", root / "state", "--concord-bin", kernel],
                env=clean_env(root), cwd=root, stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
            )
            try:
                status()
                if attempt == 0:
                    imported = cli("profile", "import-file", "loopback", config)
                    profile = re.search(r"id=([^),]+)", imported)[1]
                    cli("profile", "validate", profile)
                    cli("profile", "activate", profile)
                    cli("switch", "Local", "DIRECT")
                data = status(ready=True)
                if (data["version"].lstrip("v") != reported or data.get("daemon_version", version) != version
                        or not data.get("has_active_profile", True) or data.get("using_fallback")
                        or not any(g["name"] == "Local" and g["now"] == "DIRECT" for g in data["proxy_groups"])):
                    raise ValueError("profile or running version mismatch")
                with http.server.HTTPServer(("127.0.0.1", 0), Probe) as server:
                    server.hits = 0
                    thread = threading.Thread(target=server.serve_forever, args=(0.05,), daemon=True)
                    thread.start()
                    try:
                        for i, scheme in enumerate(("http", "socks5h"), 1):
                            response = command(root, "curl", "-q", "-sS", "--max-time", "6",
                                               "--noproxy", "", "--proxy", f"{scheme}://127.0.0.1:{port}",
                                               "-o", os.devnull, "-w", "%{http_code}",
                                               f"http://127.0.0.1:{server.server_port}/check")
                            if response != "204" or server.hits != i:
                                raise ValueError("controlled forwarding failed")
                    finally:
                        server.shutdown()
                        thread.join()
            finally:
                process.terminate()
                try:
                    process.wait(timeout=15)
                except subprocess.TimeoutExpired:
                    process.kill()
                    process.wait()
                    raise
        return version
