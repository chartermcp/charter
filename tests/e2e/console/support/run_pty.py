#!/usr/bin/env python3
"""Run a command on a PTY, feed stdin, and print the transcript."""

from __future__ import annotations

import os
import pty
import select
import sys
import time


def main() -> int:
    if len(sys.argv) < 3:
        print("usage: run_pty.py <timeout_seconds> <command> [args...]", file=sys.stderr)
        return 2

    timeout = float(sys.argv[1])
    command = sys.argv[2:]
    answers = sys.stdin.buffer.read()

    pid, fd = pty.fork()
    if pid == 0:
        os.execvp(command[0], command)
        os._exit(127)

    if answers:
        os.write(fd, answers)

    deadline = time.time() + timeout
    transcript = bytearray()
    while True:
        remaining = deadline - time.time()
        if remaining <= 0:
            try:
                os.kill(pid, 9)
            except OSError:
                pass
            os.waitpid(pid, 0)
            sys.stdout.buffer.write(transcript)
            print(f"\npty timed out after {timeout:.0f}s", file=sys.stderr)
            return 124

        ready, _, _ = select.select([fd], [], [], min(0.2, remaining))
        if fd in ready:
            try:
                chunk = os.read(fd, 4096)
            except OSError:
                chunk = b""
            if not chunk:
                break
            transcript.extend(chunk)

        waited = os.waitpid(pid, os.WNOHANG)
        if waited[0] == pid:
            while True:
                ready, _, _ = select.select([fd], [], [], 0)
                if fd not in ready:
                    break
                try:
                    chunk = os.read(fd, 4096)
                except OSError:
                    break
                if not chunk:
                    break
                transcript.extend(chunk)
            sys.stdout.buffer.write(transcript)
            return os.waitstatus_to_exitcode(waited[1])

    _, status = os.waitpid(pid, 0)
    sys.stdout.buffer.write(transcript)
    return os.waitstatus_to_exitcode(status)


if __name__ == "__main__":
    raise SystemExit(main())
