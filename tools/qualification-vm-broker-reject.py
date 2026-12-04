#!/usr/bin/env python3
"""Guest-only reachable broker that authenticates peers but rejects dispatch."""
import os
from pathlib import Path
import pwd
import socket
import struct
import subprocess

GUEST = "nut-guardian-qualification-031"


def main():
    if socket.gethostname() != GUEST or Path("/etc/guardian-vm-marker").read_text().strip() != GUEST:
        raise SystemExit("not the disposable qualification guest")
    with socket.socket(fileno=os.dup(0)) as connection:
        peer = connection.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, struct.calcsize("3i"))
        pid, uid, _ = struct.unpack("3i", peer)
        expected = subprocess.check_output(["/usr/bin/systemctl", "--system", "show",
                                            "--property=MainPID", "--value", "nut-guardian.service"])
        connection.settimeout(1)
        with connection.makefile("rb") as request:
            accept = (uid == pwd.getpwnam("nut-guardian").pw_uid and pid == int(expected)
                      and request.read(2) == b"P")
        connection.sendall(b"Y" if accept else b"N")


if __name__ == "__main__":
    main()
