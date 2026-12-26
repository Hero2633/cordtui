"""Sample an installed Linux TUI through a private PTY. Never persist screen contents."""
import argparse
import fcntl
import json
import os
from pathlib import Path
import pty
import select
import struct
import subprocess
import tempfile
import termios
import time


def usage(pid):
    base = Path("/proc") / str(pid)
    fields = (base / "stat").read_text().rsplit(")", 1)[1].split()
    ticks = int(fields[11]) + int(fields[12])
    rss = int((base / "statm").read_text().split()[1]) * os.sysconf("SC_PAGE_SIZE")
    return ticks, rss


def drain(fd, seconds):
    end = time.monotonic() + seconds
    total = 0
    while (remaining := end - time.monotonic()) > 0:
        if select.select([fd], [], [], remaining)[0]:
            data = os.read(fd, 65536)
            if not data:
                raise RuntimeError("client closed PTY")
            total += len(data)
    return total


def sample(fd, process, page, seconds, preview=None):
    os.write(fd, page)
    initial = drain(fd, 0.5 if preview else 4)
    if not initial:
        raise RuntimeError("no screen output")
    start = time.monotonic()
    ticks, peak = usage(process.pid)
    count = 0
    for _ in range(seconds):
        count += drain(fd, 1)
        now, rss = usage(process.pid)
        peak = max(peak, rss)
    elapsed = time.monotonic() - start
    names = {b"1": "dashboard", b"2": "proxies", b"3": "profiles", b"4": "requests",
             b"5": "traffic", b"6": "tools", b"\r": "general"}
    extra = dict(preview=preview, initial_bytes=initial) if preview else {}
    print(json.dumps(dict(page=names[page], **extra,
                          seconds=round(elapsed, 2), size="120x36",
                          cpu_pct=round(100 * (now - ticks) / os.sysconf("SC_CLK_TCK") / elapsed, 3),
                          peak_sample_mib=round(peak / 2**20, 2),
                          terminal_bytes_per_sec=round(count / elapsed, 2))), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=120, help="seconds per screen")
    parser.add_argument("--binary", default="cordtui")
    parser.add_argument("--socket")
    parser.add_argument("--preview", choices=("baseline", "A", "B", "C"),
                        help="use the offline design_preview example with --binary")
    args = parser.parse_args()
    if args.preview and (args.socket or Path(args.binary).name != "design_preview"):
        parser.error("--preview requires --binary pointing to design_preview and no socket")
    if args.seconds < 1:
        parser.error("duration must be positive")
    command = [args.binary]
    if args.preview:
        command.append(args.preview)
    if args.socket:
        command.extend(["--socket", args.socket])
    with tempfile.TemporaryDirectory() as home:
        env = dict(HOME=home, TERM="xterm-256color", COLORTERM="truecolor",
                   LANG="C.UTF-8", PATH=os.environ["PATH"])
        master, slave = pty.openpty()
        try:
            fcntl.ioctl(slave, termios.TIOCSWINSZ, struct.pack("HHHH", 36, 120, 0, 0))
            with subprocess.Popen(command, stdin=slave, stdout=slave, stderr=slave, env=env) as proc:
                try:
                    pages = (b"1", b"2", b"3", b"4", b"5", b"6", b"\r") if args.preview else (b"1", b"6")
                    for page in pages:
                        sample(master, proc, page, args.seconds, args.preview)
                    os.write(master, b"q")
                    if proc.wait(timeout=4):
                        raise RuntimeError("nonzero TUI exit")
                finally:
                    if proc.poll() is None:
                        proc.kill()
        finally:
            os.close(master)
            os.close(slave)


if __name__ == "__main__":
    main()
