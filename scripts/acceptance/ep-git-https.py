#!/usr/bin/env python3
"""A small Git smart-HTTP server for the WSL acceptance runs: HTTPS with a test certificate, bare repositories under
ROOT, and HTTP Basic authentication for every repository whose directory holds a file named `private`.

    ep-git-https.py ROOT PORT CERT KEY USER

It stands in for GitHub: the clone and the runner's fetch go through git's real credential-file helper. If the file
ROOT/slow exists, every request waits that many seconds first (the text of the file), so a test can drop the SSH
connection in the middle of a clone. Test use only: no hardening beyond what the test needs."""
import base64, os, ssl, subprocess, sys, time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

ROOT, port, CERT, KEY, USER = sys.argv[1:]
PORT = int(port)
TOKEN = sys.stdin.readline().rstrip("\n")


class H(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.0"

    def log_message(self, fmt, *a):  # never log headers or credentials
        sys.stderr.write("%s %s\n" % (self.command, self.path.split("?")[0]))

    def handle_any(self):
        path, _, query = self.path.partition("?")
        repo = path.lstrip("/").split("/")[0]
        if not repo.endswith(".git") or "/" in repo or ".." in repo or not os.path.isdir(os.path.join(ROOT, repo)):
            return self.send_error(404)
        if os.path.exists(os.path.join(ROOT, repo, "private")):
            want = "Basic " + base64.b64encode(f"{USER}:{TOKEN}".encode()).decode()
            if self.headers.get("Authorization") != want:
                self.send_response(401)
                self.send_header("WWW-Authenticate", 'Basic realm="ep-test"')
                self.send_header("Content-Length", "0")
                self.end_headers()
                return
        try:
            delay = float(open(os.path.join(ROOT, "slow")).read().strip() or "0")
        except (OSError, ValueError):
            delay = 0
        if delay:
            time.sleep(delay)
        n = int(self.headers.get("Content-Length") or 0)
        body = self.rfile.read(n) if n else b""
        env = dict(os.environ, GIT_PROJECT_ROOT=ROOT, GIT_HTTP_EXPORT_ALL="1", REQUEST_METHOD=self.command,
                   PATH_INFO="/" + path.lstrip("/"), QUERY_STRING=query, REMOTE_USER=USER,
                   CONTENT_TYPE=self.headers.get("Content-Type", ""), CONTENT_LENGTH=str(len(body)))
        if self.headers.get("Content-Encoding"):
            env["HTTP_CONTENT_ENCODING"] = self.headers["Content-Encoding"]
        p = subprocess.run(["git", "http-backend"], input=body, env=env, capture_output=True)
        head, _, out = p.stdout.partition(b"\r\n\r\n")
        status = 200
        headers = []
        for line in head.decode().split("\r\n"):
            k, _, v = line.partition(":")
            if k.lower() == "status":
                status = int(v.strip().split()[0])
            elif k:
                headers.append((k, v.strip()))
        self.send_response(status)
        for k, v in headers:
            self.send_header(k, v)
        self.send_header("Content-Length", str(len(out)))
        self.end_headers()
        self.wfile.write(out)

    do_GET = do_POST = handle_any


srv = ThreadingHTTPServer(("127.0.0.1", PORT), H)
ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
ctx.load_cert_chain(CERT, KEY)
srv.socket = ctx.wrap_socket(srv.socket, server_side=True)
srv.serve_forever()
