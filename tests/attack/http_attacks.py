"""HTTP attacks on a running SaveBridge window server.

Usage: python3 -I tests/attack/http_attacks.py URL_WITH_TOKEN [PID]

URL_WITH_TOKEN is the address `savebridge gui --no-open` prints (with #t=).
With the server's PID on Linux, memory and thread counts are checked too;
elsewhere only whether the server keeps answering. Each attack prints PASS
or FAIL with what happened. The attacks need nothing but the address: no
game data, and the token only for the checks that must pass it.
"""
import json, os, socket, sys, threading, time, urllib.parse

url = sys.argv[1]
pid = int(sys.argv[2]) if len(sys.argv) > 2 else None
u = urllib.parse.urlsplit(url)
host, port = u.hostname, u.port
token = urllib.parse.parse_qs(u.fragment).get("t", [""])[0]
results = []

def rss_mb():
    if pid is None or not os.path.exists(f"/proc/{pid}/status"):
        return 0
    with open(f"/proc/{pid}/status") as f:
        for line in f:
            if line.startswith("VmRSS:"):
                return int(line.split()[1]) / 1024
    return -1

def threads():
    if pid is None or not os.path.isdir(f"/proc/{pid}/task"):
        return 0
    return len(os.listdir(f"/proc/{pid}/task"))

def api(path, body=None, tok=token, timeout=10):
    s = socket.create_connection((host, port), timeout=timeout)
    data = json.dumps(body).encode() if body is not None else b""
    method = "POST" if body is not None else "GET"
    req = (f"{method} {path} HTTP/1.1\r\nHost: {host}:{port}\r\nX-SaveBridge-Token: {tok}\r\n"
           f"Content-Type: application/json\r\nContent-Length: {len(data)}\r\nConnection: close\r\n\r\n").encode() + data
    s.sendall(req)
    out = b""
    while True:
        try:
            c = s.recv(65536)
        except socket.timeout:
            break
        if not c:
            break
        out += c
    s.close()
    head, _, rest = out.partition(b"\r\n\r\n")
    status = int(head.split(b" ")[1]) if head else 0
    return status, rest

def check(name, ok, detail):
    results.append((name, ok))
    print(("PASS " if ok else "FAIL ") + name + ": " + detail, flush=True)

def alive():
    try:
        st, _ = api("/api/info", timeout=5)
        return st == 200
    except Exception as e:
        return False

# 1. a request line with no end
before = rss_mb()
s = socket.create_connection((host, port))
sent = 0
chunk = b"A" * (1 << 20)
try:
    s.sendall(b"GET /")
    for _ in range(300):  # up to 300 MB
        s.sendall(chunk)
        sent += len(chunk)
except Exception:
    pass
s.close()
time.sleep(0.5)
after = rss_mb()
check("endless request line", alive() and after - before < 50, f"sent {sent >> 20} MB with no newline; memory {before:.0f} -> {after:.0f} MB; server answers: {alive()}")

# 2. one endless header line
s = socket.create_connection((host, port))
sent = 0
try:
    s.sendall(f"GET /api/info HTTP/1.1\r\nHost: {host}:{port}\r\nX-Junk: ".encode())
    for _ in range(200):
        s.sendall(chunk)
        sent += len(chunk)
except Exception:
    pass
s.close()
time.sleep(0.5)
check("endless header line", alive() and rss_mb() - before < 50, f"sent {sent >> 20} MB in one header; memory now {rss_mb():.0f} MB")

# 3. many idle connections
idle = []
t0 = threads()
for _ in range(400):
    try:
        idle.append(socket.create_connection((host, port), timeout=5))
    except Exception:
        break
time.sleep(1.0)
t1 = threads()
ok_during = alive()
for c in idle:
    c.close()
check("400 idle connections", t1 - t0 < 100, f"threads {t0} -> {t1} with {len(idle)} idle sockets; a real request during the flood answered: {ok_during}")
time.sleep(0.5)

# 4. slowloris: one byte every 2 s
s = socket.create_connection((host, port))
start = time.time()
closed_after = None
try:
    s.sendall(b"GET /api/info HTTP/1.1\r\n")
    while time.time() - start < 40:
        time.sleep(2)
        s.sendall(b"X")
        s.settimeout(0.05)
        try:
            if s.recv(10) == b"":
                closed_after = time.time() - start
                break
        except socket.timeout:
            pass
        except OSError:
            closed_after = time.time() - start
            break
except OSError:
    closed_after = time.time() - start
s.close()
check("slow sender", closed_after is not None and closed_after < 20, f"closed after {closed_after if closed_after is None else round(closed_after, 1)} s")

# 5. token and origin checks still hold
st, _ = api("/api/info", tok="wrong")
check("wrong token", st == 403, f"status {st}")

# 6. raw hex reads outside save images
for p in ["/etc/passwd", os.path.expanduser("~/.bashrc"), "/proc/self/environ", "C:\\Windows\\win.ini", os.path.expanduser("~/.ssh/id_rsa")]:
    st, body = api("/api/hex", {"raw": True, "path": p, "offset": 0, "length": 64})
    leaked = b"root:" in body or b"PATH" in body or b"[fonts]" in body or b"PRIVATE KEY" in body
    check(f"raw hex of {p}", st != 200 and not leaked, f"status {st}, leaked: {leaked}")

# 7. huge Content-Length on a JSON endpoint
s = socket.create_connection((host, port), timeout=10)
s.sendall(f"POST /api/scan HTTP/1.1\r\nHost: {host}:{port}\r\nX-SaveBridge-Token: {token}\r\nContent-Length: 99999999999\r\n\r\n".encode())
try:
    resp = s.recv(200)
except socket.timeout:
    resp = b"(no answer)"
s.close()
check("huge Content-Length", b" 400" in resp[:20] or b" 413" in resp[:20], resp[:60].decode(errors="replace"))

print("SUMMARY", sum(1 for _, ok in results if ok), "of", len(results), "passed")
sys.exit(0 if all(ok for _, ok in results) else 1)
