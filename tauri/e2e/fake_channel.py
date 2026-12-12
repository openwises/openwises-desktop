#!/usr/bin/env python3
"""Test-only stand-in for a node's channel endpoint (0.3.35 e2e).

A minimal WebSocket server (RFC 6455, binary frames) that joins each connection
to the throwaway sshd, like the node's /c endpoint does. Stdlib only.
Usage: fake_channel.py <listen_ip> <port> <sshd_port>
"""
import base64
import hashlib
import socket
import sys
import threading
from socketserver import StreamRequestHandler, ThreadingTCPServer

IP, PORT, SSHD_PORT = sys.argv[1], int(sys.argv[2]), int(sys.argv[3])
GUID = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11"


def read_exact(f, n):
    b = b""
    while len(b) < n:
        c = f.read(n - len(b))
        if not c:
            raise EOFError
        b += c
    return b

# ---- 0.3.39: HTTPS streaming fallback (node 1.0.25 wire), plain HTTP here --------------------
import json, os, secrets, time
NO_WS = os.environ.get("NO_WS") == "1"
STREAMS = {}
LOCK = threading.Lock()


class Stream:
    def __init__(self):
        self.up = socket.create_connection(("127.0.0.1", SSHD_PORT))
        self.data = bytearray()  # every byte sshd sent (test only: no trimming)
        self.ended = False
        self.cv = threading.Condition()
        self.next_seq = 0
        self.held = {}
        threading.Thread(target=self.pump, daemon=True).start()

    def pump(self):
        try:
            while True:
                d = self.up.recv(65536)
                if not d:
                    break
                with self.cv:
                    self.data += d
                    self.cv.notify_all()
        except OSError:
            pass
        with self.cv:
            self.ended = True
            self.cv.notify_all()

    def put(self, seq, body):
        with self.cv:
            if seq < self.next_seq:
                return
            self.held[seq] = body
            while self.next_seq in self.held:
                self.up.sendall(self.held.pop(self.next_seq))
                self.next_seq += 1


def stream_request(h, method, path, headers):
    def reply(code, body=b"", ctype="application/json"):
        h.wfile.write(("HTTP/1.1 %d X\r\nContent-Type: %s\r\nContent-Length: %d\r\nCache-Control: no-store\r\n\r\n" % (code, ctype, len(body))).encode() + body)
        h.wfile.flush()
    n = int(headers.get("content-length", "0") or 0)
    body = read_exact(h.rfile, n) if n else b""
    p, _, q = path.partition("?")
    parts = p.split("/")  # ['', 'market', 'stream', sid|open, ...]
    if method == "POST" and p == "/market/stream/open":
        sid = secrets.token_hex(32)
        with LOCK:
            STREAMS[sid] = Stream()
        print("stream open %s" % h.client_address[0], flush=True)
        return reply(200, json.dumps({"sid": sid, "keepalive": 15, "idle": 60, "up_max": 65536}).encode())
    sid = parts[3] if len(parts) > 3 else ""
    st = STREAMS.get(sid)
    if st is None:
        return reply(404)
    if method == "DELETE":
        with LOCK:
            STREAMS.pop(sid, None)
        try:
            st.up.close()
        except OSError:
            pass
        return reply(204)
    if method == "POST" and len(parts) > 4 and parts[4] == "up":
        qs = dict(x.split("=", 1) for x in q.split("&") if "=" in x)
        if "seq" not in qs:  # ack only
            return reply(204)
        seq = int(qs["seq"])
        st.put(seq, body)
        return reply(204)
    if method == "GET" and len(parts) > 4 and parts[4] == "down":
        frm = int(dict(x.split("=", 1) for x in q.split("&") if "=" in x).get("from", "0"))
        h.wfile.write(b"HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nTransfer-Encoding: chunked\r\nCache-Control: no-store\r\n\r\n")
        h.wfile.flush()

        def chunk(b):
            h.wfile.write(b"%x\r\n" % len(b) + b + b"\r\n")
            h.wfile.flush()
        pos = frm
        try:
            while True:
                with st.cv:
                    if pos >= len(st.data) and not st.ended:
                        st.cv.wait(15)
                    d = bytes(st.data[pos:pos + 65536]); ended = st.ended and pos + len(d) >= len(st.data)
                if d:
                    chunk(bytes([1]) + len(d).to_bytes(4, "big") + d); pos += len(d)
                elif ended:
                    chunk(bytes([2, 0, 0, 0, 0])); chunk(b""); return "close"
                else:
                    chunk(bytes([0, 0, 0, 0, 0]))
        except OSError:
            return "close"
    return reply(404)


def http_loop(h, first_line, headers):
    """Plain HTTP requests on one keep-alive connection (stream endpoints)."""
    line, hd = first_line, headers
    while True:
        method, path = line.split(" ")[0], line.split(" ")[1]
        if stream_request(h, method, path, hd) == "close":
            return
        head = b""
        while not head.endswith(b"\r\n\r\n"):
            c = h.rfile.read(1)
            if not c:
                return
            head += c
        ls = head.decode("latin-1").split("\r\n")
        line = ls[0]
        hd = {l.split(":", 1)[0].strip().lower(): l.split(":", 1)[1].strip() for l in ls[1:] if ":" in l}


class H(StreamRequestHandler):
    def handle(self):
        head = b""
        while not head.endswith(b"\r\n\r\n"):
            c = self.rfile.read(1)
            if not c:
                return
            head += c
        lines = head.decode("latin-1").split("\r\n")
        if lines[0].split(" ")[1].startswith("/market/stream/"):
            hd = {l.split(":", 1)[0].strip().lower(): l.split(":", 1)[1].strip() for l in lines[1:] if ":" in l}
            return http_loop(self, lines[0], hd)
        if NO_WS:  # a proxy that refuses WebSocket upgrades
            print("channel upgrade refused (NO_WS)", flush=True)
            self.wfile.write(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n"); self.wfile.flush()
            return
        key = next((l.split(":", 1)[1].strip() for l in lines if l.lower().startswith("sec-websocket-key:")), "")
        print("channel open %s %s" % (self.client_address[0], lines[0].split(" ")[1].split("?")[0]), flush=True)
        acc = base64.b64encode(hashlib.sha1((key + GUID).encode()).digest()).decode()
        # cf-ray as Cloudflare would add it (the app treats a 101 without it as interception for *.openwises.com).
        self.wfile.write(("HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: %s\r\ncf-ray: e2e-fake\r\n\r\n" % acc).encode())
        self.wfile.flush()
        up = socket.create_connection(("127.0.0.1", SSHD_PORT))
        sock = self.connection

        def down():  # sshd -> client: unmasked binary frames
            try:
                while True:
                    d = up.recv(65536)
                    if not d:
                        break
                    n = len(d)
                    hdr = bytes([0x82, n]) if n < 126 else (bytes([0x82, 126]) + n.to_bytes(2, "big") if n < 65536 else bytes([0x82, 127]) + n.to_bytes(8, "big"))
                    sock.sendall(hdr + d)
            except OSError:
                pass
            try:
                sock.sendall(b"\x88\x00")
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass

        threading.Thread(target=down, daemon=True).start()
        try:
            while True:  # client -> sshd: masked frames
                b0, b1 = read_exact(self.rfile, 2)
                op, n = b0 & 0x0F, b1 & 0x7F
                if n == 126:
                    n = int.from_bytes(read_exact(self.rfile, 2), "big")
                elif n == 127:
                    n = int.from_bytes(read_exact(self.rfile, 8), "big")
                mask = read_exact(self.rfile, 4) if b1 & 0x80 else b"\0\0\0\0"
                data = bytes(x ^ mask[i % 4] for i, x in enumerate(read_exact(self.rfile, n)))
                if op == 8:
                    break
                if op == 9:  # ping -> pong
                    sock.sendall(bytes([0x8A, len(data)]) + data)
                    continue
                if op in (0, 1, 2):
                    up.sendall(data)
        except (EOFError, OSError, ValueError):
            pass
        try:
            up.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass
        up.close()


class S(ThreadingTCPServer):
    allow_reuse_address = True
    daemon_threads = True


S((IP, PORT), H).serve_forever()
