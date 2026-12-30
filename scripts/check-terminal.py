"""Exercise a built binary in two Linux pseudo-terminals with a real loopback socket."""

import os
import pty
import re
import select
import signal
import sys
import termios
import time
from contextlib import contextmanager


class Terminal:
    def __init__(self, fd):
        self.fd = fd
        self.pending = b""

    def send(self, value):
        os.write(self.fd, value)

    def wait(self, pattern):
        deadline = time.monotonic() + 10
        while True:
            match = re.search(pattern, self.pending)
            if match:
                self.pending = self.pending[match.end():]
                return match
            remaining = deadline - time.monotonic()
            if remaining <= 0 or not select.select([self.fd], [], [], remaining)[0]:
                # Never dump terminal buffers. They may contain the invitation.
                raise TimeoutError(f"Missing terminal output matching {pattern!r}")
            block = os.read(self.fd, 65536)
            if not block:
                raise RuntimeError("Terminal closed unexpectedly")
            self.pending += block


@contextmanager
def start(*args):
    binary = sys.argv[1]
    pid, fd = pty.fork()
    if pid == 0:
        termios.tcsetwinsize(0, (28, 112))
        os.environ.pop("NO_COLOR", None)
        os.environ["TERM"] = "xterm-256color"
        os.execv(binary, [binary, *args])
    term = Terminal(fd)
    try:
        yield term
        term.send(b"\x03\x03")
        term.wait(rb"\x1b\[\?1049l")
        assert termios.tcgetattr(fd)[3] & termios.ECHO
    finally:
        os.close(fd)
        for _ in range(100):
            ended, status = os.waitpid(pid, os.WNOHANG)
            if ended:
                break
            time.sleep(0.02)
        else:
            os.kill(pid, signal.SIGKILL)
            os.waitpid(pid, 0)
            raise TimeoutError("Nightwire did not exit")
    assert os.waitstatus_to_exitcode(status) == 0


def main():
    with start("host", "Smoke test", "--name", "Alex") as host:
        host.wait(b"Invite a teammate")
        host.send(b"\x1bOR")  # F3
        address = host.wait(rb"nightwire join (127\.0\.0\.1:\d+)")[1].decode()
        code = host.wait(rb"\x1b\[[0-9;]*m([A-Za-z0-9_-]{64})")[1]
        host.send(b"\x1b")
        host.wait(b"Invite a teammate")
        with start("join", address, "--name", "Lee") as guest:
            guest.wait(b"then press Enter > ")
            for _ in range(100):
                if not termios.tcgetattr(guest.fd)[3] & termios.ECHO:
                    break
                time.sleep(0.01)
            else:
                raise RuntimeError("Invitation prompt left echo enabled")
            guest.send(code + b"\r")
            guest.wait(b"NIGHTWIRE")
            host.wait(b"Lee joined")
            host.send(b"/ask Ship the build?\r")
            guest.wait(rb"Ship the build\?")
            guest.send(b"/hold Waiting for QA\r")
            host.wait(b"Waiting for QA")
            guest.send(b"/ready\r")
            host.wait(b"Lee is ready")
            host.send(b"/ready\r")
            guest.wait(b"All 2 ready")
            guest.send(b"\x1b[200~Final check\x1b[201~\r")
            host.wait(b"Final check")
        host.wait(b"team changed")
    print("Terminal chat, hold, ready, paste, disconnect and cleanup passed.")


if __name__ == "__main__":
    main()
