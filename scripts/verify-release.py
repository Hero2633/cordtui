"""Check the four Linux archives, then run each native pair in a clean directory."""
import argparse
import hashlib
from pathlib import Path
import platform
import re
import subprocess
import tarfile
import tomllib

ARCHES = {"x86_64": 62, "aarch64": 183}
PROGRAMS = ("cordtui", "cordd")
DOCS = ("LICENSE", "THIRD_PARTY_NOTICES.md")


def verify(dist, dest, version, require_manifest):
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        raise ValueError("the workspace version must be a stable release")
    native = platform.machine()
    if native not in ARCHES:
        raise ValueError("use an x86-64 or ARM64 Linux runner")
    names = {
        f"cordtui-v{version}-{arch}-unknown-linux-{abi}.tar.gz": (arch, abi)
        for arch in ARCHES for abi in ("gnu", "musl")
    }
    if {p.name for p in dist.glob("*.tar.gz")} != names.keys():
        raise ValueError("expected exactly four named archives")
    sums = {name: hashlib.sha256((dist / name).read_bytes()).hexdigest() for name in names}
    if require_manifest:
        rows = (dist / "SHA256SUMS").read_text().splitlines()
        if sorted(rows) != sorted(f"{digest}  {name}" for name, digest in sums.items()):
            raise ValueError("missing, duplicate or incorrect checksums")
    dest.mkdir(parents=True, exist_ok=False)
    for name, (arch, abi) in names.items():
        with tarfile.open(dist / name, "r:gz") as archive:
            if sorted(archive.getnames()) != sorted(PROGRAMS + DOCS):
                raise ValueError(f"{name} must contain exactly two programs and two notices")
            for item in archive:
                if not item.isreg() or item.size > 128 * 2**20:
                    raise ValueError(f"unexpected member in {name}")
                data = archive.extractfile(item).read()
                if item.name in DOCS:
                    if data != Path(item.name).read_bytes():
                        raise ValueError(f"incorrect {item.name} in {name}")
                    continue
                if (data[:6] != b"\x7fELF\x02\x01" or int.from_bytes(data[18:20], "little") != ARCHES[arch]
                        or item.mode & 0o111 != 0o111 or item.mode & 0o6000):
                    raise ValueError(f"invalid ELF or permissions in {name}")
                if arch == native:
                    binary = dest / abi / item.name
                    binary.parent.mkdir(exist_ok=True)
                    binary.write_bytes(data)
                    binary.chmod(0o755)
                    result = subprocess.run([binary, "--version"], stdin=subprocess.DEVNULL,
                                            capture_output=True, text=True, check=True, timeout=10)
                    if result.stdout.strip() != f"{item.name} {version}":
                        raise ValueError(f"unexpected program version in {name}")
        print(f"{sums[name]}  {name}")
    print(f"Both {native} pairs reported {version}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("dist", type=Path)
    parser.add_argument("dest", type=Path, help="new directory for native smoke tests")
    parser.add_argument("--require-manifest", action="store_true")
    args = parser.parse_args()
    workspace = tomllib.loads(Path("Cargo.toml").read_text())["workspace"]
    verify(args.dist, args.dest, workspace["package"]["version"], args.require_manifest)
