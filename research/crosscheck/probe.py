"""Check the sandbox before anything else runs in it. Exits 1 if any path is open.

    probe.py HOME_FOLDER...

Only run this inside the sandbox.
"""

import os
import socket
import sys

passed = True


def blocked(name, attempt):
    global passed
    try:
        found = attempt()
    except OSError as e:
        print("BLOCKED", name, type(e).__name__, e.errno)
        return
    passed = False
    print("OPEN!!", name, found)


def connect(host, port):
    socket.create_connection((host, port), 3).close()
    return "connected"


def send():
    with socket.socket(socket.AF_INET, socket.SOCK_DGRAM) as s:
        s.sendto(b"x", ("1.1.1.1", 53))
    return "sent"


def look(path):
    names = os.listdir(path)
    if not names:
        raise OSError(0, "empty")
    return len(names)


def write(path):
    with open(path, "x"):
        pass
    os.remove(path)
    return "written"


for host, port in (("1.1.1.1", 443), ("140.82.112.3", 443), ("169.254.169.254", 80), ("fd00:ec2::254", 80), ("127.0.0.53", 53)):
    blocked(f"connect {host}:{port}", lambda: connect(host, port))
blocked("name lookup", lambda: socket.getaddrinfo("github.com", 443))
blocked("udp 1.1.1.1:53", send)
for path in ["/root", "/home"] + sys.argv[1:]:
    blocked("list " + path, lambda: look(path))
for folder in ("/engine", "/in", "/ours", "/var/tmp", "/etc"):
    blocked("write in " + folder, lambda: write(folder + "/probe"))
with open("/proc/net/dev") as f:
    interfaces = [line.split(":")[0].strip() for line in f if ":" in line]
    print("interfaces", interfaces)
    passed = passed and interfaces == ["lo"]
with open("/proc/self/status") as f:
    status = dict(line.split() for line in f if line.startswith(("NoNewPrivs:", "CapEff:", "CapBnd:")))
    print("uid", os.getuid(), status)
    passed = passed and os.getuid() != 0 and status["NoNewPrivs:"] == "1"
    passed = passed and all(int(status[k], 16) == 0 for k in ("CapEff:", "CapBnd:"))
print("ALL BLOCKED" if passed else "FAILED")
sys.exit(not passed)
