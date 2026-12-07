"""Exercise offline console password recovery through a Unix pseudo-terminal."""

import errno
import os
from pathlib import Path
import select
import subprocess
import sys
import tempfile
import time

from openlynx_smoke import BINARY, gateway_environment

if os.name == "posix":
    import pty
    import termios


def wait_for_output(process, marker, timeout=8):
    deadline = time.monotonic() + timeout
    output = bytearray()
    os.set_blocking(process.stdout.fileno(), False)
    while marker not in output:
        try:
            output.extend(os.read(process.stdout.fileno(), 4096))
        except BlockingIOError:
            pass
        if process.poll() is not None:
            raise AssertionError(f"openlynx exited early ({process.returncode}): {output.decode(errors='replace')}")
        if time.monotonic() >= deadline:
            raise AssertionError(f"timed out waiting for {marker!r}: {output.decode(errors='replace')}")
        time.sleep(0.02)
    return bytes(output)


def start_gateway(binary, args, environment):
    process = subprocess.Popen(
        [binary, *args, "--listen", "127.0.0.1:0"],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        env=environment,
    )
    try:
        wait_for_output(process, b"Proxy listener started")
    except Exception:
        process.terminate()
        process.communicate(timeout=8)
        raise
    return process


def stop_gateway(process):
    process.terminate()
    output, _ = process.communicate(timeout=8)
    assert process.returncode == 0, output.decode(errors="replace")


def read_until(master, output, marker, deadline):
    while marker not in output:
        remaining = deadline - time.monotonic()
        if remaining <= 0:
            raise AssertionError(f"timed out waiting for {marker!r}: {output.decode(errors='replace')}")
        readable, _, _ = select.select([master], [], [], remaining)
        if not readable:
            continue
        try:
            output.extend(os.read(master, 4096))
        except OSError as error:
            if error.errno != errno.EIO:
                raise
            break


def wait_until_hidden(master, deadline):
    while termios.tcgetattr(master)[3] & termios.ECHO:
        if time.monotonic() >= deadline:
            raise AssertionError("password input echo was not disabled")
        time.sleep(0.005)


def tty_password(binary, arguments, password, environment):
    pid, master = pty.fork()
    if pid == 0:
        os.execve(binary, [binary, *arguments], environment)
    output = bytearray()
    deadline = time.monotonic() + 15
    try:
        read_until(master, output, b"New console password: ", deadline)
        wait_until_hidden(master, deadline)
        os.write(master, password.encode() + b"\n")
        read_until(master, output, b"Confirm new console password: ", deadline)
        wait_until_hidden(master, deadline)
        os.write(master, password.encode() + b"\n")
        while True:
            waited, status = os.waitpid(pid, os.WNOHANG)
            if waited:
                code = os.waitstatus_to_exitcode(status)
                break
            read_until(master, output, b"Console password updated.", deadline)
            if time.monotonic() >= deadline:
                raise AssertionError("password command did not exit")
            time.sleep(0.02)
        assert code == 0, output.decode(errors="replace")
        assert password.encode() not in output
        assert b"current" not in output.lower()
        return bytes(output)
    finally:
        os.close(master)
        try:
            waited, _ = os.waitpid(pid, os.WNOHANG)
        except ChildProcessError:
            waited = pid
        if not waited:
            os.kill(pid, 9)
            os.waitpid(pid, 0)


def run(binary, *arguments, environment):
    return subprocess.run(
        [binary, *arguments],
        capture_output=True,
        env=environment,
        timeout=15,
    )


def main():
    if os.name != "posix":
        print("openlynx console CLI pseudo-TTY test skipped outside Unix")
        return
    binary = str(Path(sys.argv[1] if len(sys.argv) > 1 else BINARY).resolve())
    with tempfile.TemporaryDirectory(prefix="openlynx-console-cli-") as directory:
        root = Path(directory)
        environment = gateway_environment(root)

        help_result = run(binary, "console", environment=environment)
        assert help_result.returncode == 0
        assert b"passwd" in help_result.stdout
        marker = b"accidental-plaintext-marker"
        for arg in (marker.decode(), "--clear=" + marker.decode()):
            rejected = run(binary, "console", "passwd", arg, environment=environment)
            assert rejected.returncode != 0
            assert marker not in rejected.stdout + rejected.stderr
            assert b"terminal prompt" in rejected.stderr

        default_database = root / ".openlynx" / "openlynx.db"
        gateway = start_gateway(binary, [], environment)
        try:
            busy = run(binary, "console", "passwd", "--clear", environment=environment)
            assert busy.returncode != 0
            assert b"stop" in busy.stderr.lower()
        finally:
            stop_gateway(gateway)
        assert default_database.is_file()

        tty_password(binary, ["console", "passwd"], "first-default-password!", environment)
        # Recovery deliberately asks for only a new password, even when one is already set.
        tty_password(binary, ["console", "passwd"], "replacement-password!", environment)
        cleared = run(binary, "console", "passwd", "--clear", environment=environment)
        assert cleared.returncode == 0, cleared.stderr.decode(errors="replace")

        custom_database = root / "custom.db"
        custom_environment = {**environment, "OPENLYNX_DATABASE": str(custom_database)}
        gateway = start_gateway(binary, [], custom_environment)
        try:
            busy = run(binary, "console", "passwd", "--clear", environment=custom_environment)
            assert busy.returncode != 0 and b"stop" in busy.stderr.lower(), busy.stderr
            explicit = run(binary, "console", "passwd", "--database", str(default_database),
                           "--clear", environment=custom_environment)
            assert explicit.returncode == 0, explicit.stderr
        finally:
            stop_gateway(gateway)
        assert custom_database.is_file()
        tty_password(
            binary,
            ["console", "passwd"],
            "custom-database-password!",
            custom_environment,
        )
        cleared = run(
            binary,
            "console",
            "passwd",
            "--database",
            str(custom_database),
            "--clear",
            environment=environment,
        )
        assert cleared.returncode == 0, cleared.stderr.decode(errors="replace")

        missing = root / "missing.db"
        rejected = run(
            binary,
            "console",
            "passwd",
            "--database",
            str(missing),
            "--clear",
            environment=environment,
        )
        assert rejected.returncode != 0
        assert not missing.exists()

        empty_home = root / "empty-home"
        empty_home.mkdir()
        empty_environment = {**environment, "HOME": str(empty_home)}
        rejected = run(binary, "console", "passwd", "--clear", environment=empty_environment)
        assert rejected.returncode != 0
        assert not (empty_home / ".openlynx").exists()

    print("OpenLynx offline console CLI passed: help, default/custom DB, busy, TTY, recovery, clear")


if __name__ == "__main__":
    main()
