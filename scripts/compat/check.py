#!/usr/bin/env python3
"""Produce new, read-only compatibility evidence. Never modify the built-in matrix."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import platform
import re
import subprocess
import sys
import tarfile
import tempfile
from urllib.parse import quote

from runtime import exercise

REPO = "concord-net/concord"
API = f"https://api.github.com/repos/{REPO}"
# 只供工作流查询发布元数据。移出子进程环境，避免交给下载的程序或构建脚本。
API_TOKEN = os.environ.pop("CORDTUI_CHECK_API_TOKEN", "")
BASELINE = Path("crates/concord-ipc/tests/fixtures/concord_api_schema.json")
NUMBER = r"(?:0|[1-9][0-9]*)"
TAG = re.compile(rf"v?{NUMBER}\.{NUMBER}\.{NUMBER}(?:\+{NUMBER})?")


def fetch(url, limit=2**20):
    args = ["curl", "-q", "-fsS", "--proto", "=https", "--max-time", "90", "--retry", "2",
            "--max-filesize", str(limit), "-A", "cordtui-compat"]
    header = b""
    if API_TOKEN and url.startswith(API + "/"):
        # 携带只读凭据的请求不跟随重定向，也不在进程参数中显示请求头。
        args.extend(["--header", "@-"])
        header = f"Authorization: Bearer {API_TOKEN}\n".encode()
    else:
        args.append("--location")
    return subprocess.run(
        args + [url], input=header, stdout=subprocess.PIPE, stderr=subprocess.DEVNULL,
        timeout=280, check=True,
    ).stdout


def latest():
    release = json.loads(fetch(f"{API}/releases/latest"))
    tag = release["tag_name"]
    if release["draft"] is not False or release["prerelease"] is not False or not TAG.fullmatch(tag):
        raise ValueError("no stable release")
    encoded = quote(tag, safe="")
    obj = json.loads(fetch(f"{API}/git/ref/tags/{encoded}"))["object"]
    for _ in range(4):
        if not re.fullmatch("[0-9a-f]{40}", obj["sha"]):
            raise ValueError("invalid git object")
        if obj["type"] == "commit":
            break
        if obj["type"] != "tag":
            raise ValueError("expected release tag")
        obj = json.loads(fetch(f"{API}/git/tags/{obj['sha']}"))["object"]
    else:
        raise ValueError("cannot peel release tag")
    target = release["target_commitish"]
    if re.fullmatch("[0-9a-f]{40}", target) and target != obj["sha"]:
        raise ValueError("tag no longer matches the release")
    return tag, obj["sha"], {asset["name"] for asset in release["assets"]}


def sha(data):
    return hashlib.sha256(data).hexdigest()


def entry(sums, name):
    rows = [line.split() for line in sums.splitlines()]
    found = [row[0] for row in rows if len(row) == 2 and row[1].removeprefix("*").removeprefix("./") == name]
    if len(found) != 1 or not re.fullmatch("[0-9a-fA-F]{64}", found[0]):
        raise ValueError("missing or duplicate checksum")
    return found[0].lower()


def binary(root, tag, arch, assets):
    base = f"https://github.com/{REPO}/releases/download/{quote(tag, safe='')}"
    prefix = f"concord-{tag.replace('+', '.')}-{arch}-unknown-linux-"
    if "SHA256SUMS" not in assets:
        raise ValueError("no manifest")
    sums = fetch(f"{base}/SHA256SUMS").decode()
    verified = {}
    for abi in ("gnu", "musl"):
        name = prefix + abi
        archive = name + ".tar.gz"
        if name not in assets or archive not in assets:
            raise ValueError("asset missing")
        digest = entry(sums, archive)
        expected = entry(sums, name)
        data = fetch(f"{base}/{archive}", 256 * 2**20)
        if sha(data) != digest:
            raise ValueError("archive checksum mismatch")
        path = root / archive
        path.write_bytes(data)
        with tarfile.open(path) as tar:
            for file in ("concord", "libconcord_tsnet.so"):
                items = [i for i in tar if i.name.removeprefix("./") == file]
                if len(items) != 1 or not items[0].isreg() or items[0].size > 256 * 2**20:
                    raise ValueError("missing or invalid archive member")
                content = tar.extractfile(items[0]).read()
                machine = {"x86_64": 62, "aarch64": 183}[arch]
                if content[:6] != b"\x7fELF\x02\x01" or int.from_bytes(content[18:20], "little") != machine:
                    raise ValueError("wrong architecture")
                if file == "concord" and sha(content) != expected:
                    raise ValueError("binary checksum mismatch")
                if abi == "gnu":
                    (root / file).write_bytes(content)
        verified[abi] = {"archive": digest, "binary": expected}
    kernel = root / "concord"
    kernel.chmod(0o700)
    return kernel, verified


def contract(schema=None):
    env = os.environ.copy()
    env.pop("CORDTUI_CONTRACT_SCHEMA", None)
    if schema:
        env["CORDTUI_CONTRACT_SCHEMA"] = str(schema.resolve())
    return subprocess.run(["cargo", "test", "--locked", "-p", "cordtui-concord-ipc", "--test", "contract"],
                          env=env, timeout=600).returncode


def assess(report, root, bins):
    arch = report["arch"]
    if arch not in ("x86_64", "aarch64") or platform.system() != "Linux":
        raise ValueError("unsupported validation platform")
    tag, commit, assets = latest()
    report.update(concord=tag, commit=commit, step="assets")
    kernel, report["checksums"] = binary(root, tag, arch, assets)
    report["step"] = "schema"
    schema = root / "release.json"
    data = fetch(f"https://raw.githubusercontent.com/{REPO}/{commit}/schema/api.json", 8 * 2**20)
    schema.write_bytes(data)
    current = json.loads(data)
    baseline = json.loads(BASELINE.read_bytes())
    known = {m["name"] for m in baseline["methods"]}
    provided = {m["name"] for m in current["methods"]}
    report.update(baseline_sha256=sha(BASELINE.read_bytes()), schema_sha256=sha(data),
                  new_methods=len(provided - known), absent_methods=len(known - provided), step="baseline")
    if contract() != 0:
        raise RuntimeError("baseline failed")
    report["step"] = "contract"
    if contract(schema) != 0:
        # 只有在基线正常时才用同一份上游定义复核差异。
        if contract(schema) != 0 and contract() == 0:
            report["status"] = "incompatible"
        return
    report["step"] = "runtime"
    report["cordtui"] = exercise(bins, kernel, tag)
    report.update(step="complete", runtime="gnu", scope=["contract", "startup", "config", "restart",
                  "selection", "http", "socks5"], status="verified")


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--bin-dir", type=Path, required=True)
    parser.add_argument("--report", type=Path, required=True)
    args = parser.parse_args()
    if args.report.exists():
        parser.error("use a new report path to preserve earlier evidence")
    report = {"status": "check_failed", "step": "discover", "arch": platform.machine()}
    try:
        with tempfile.TemporaryDirectory(prefix="cordtui-contract-") as work:
            assess(report, Path(work), args.bin_dir.resolve())
    except Exception as error:
        report["error"] = type(error).__name__
    args.report.write_text(json.dumps(report, indent=2, sort_keys=True) + "\n")
    print(f"{report['arch']} {report['status']} ({report['step']})")
    return 0 if report["status"] == "verified" else 1


if __name__ == "__main__":
    sys.exit(main())
