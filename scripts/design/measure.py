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


def sample(fd, process, page, seconds):
    os.write(fd, page)
    if not drain(fd, 4):
        raise RuntimeError("no screen output")
    start = time.monotonic()
    ticks, peak = usage(process.pid)
    count = 0
    for _ in range(seconds):
        count += drain(fd, 1)
        now, rss = usage(process.pid)
        peak = max(peak, rss)
    elapsed = time.monotonic() - start
    print(json.dumps(dict(page="dashboard" if page == b"1" else "tools",
                          seconds=round(elapsed, 2), size="120x36",
                          cpu_pct=round(100 * (now - ticks) / os.sysconf("SC_CLK_TCK") / elapsed, 3),
                          peak_sample_mib=round(peak / 2**20, 2),
                          terminal_bytes_per_sec=round(count / elapsed, 2))), flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--seconds", type=int, default=120, help="seconds per screen")
    parser.add_argument("--binary", default="cordtui")
    parser.add_argument("--socket")
    args = parser.parse_args()
    if args.seconds < 1:
        parser.error("duration must be positive")
    command = [args.binary]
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
                    for page in (b"1", b"6"):
                        sample(master, proc, page, args.seconds)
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
