"""Optional single-household relay. Terminate HTTPS at your own reverse proxy."""
import argparse
import base64
import hashlib
import hmac
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
import re
import secrets
import sqlite3

LIMIT = 768 * 1024


def encode(data):
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode()


def database(path, secret):
    with sqlite3.connect(path) as db:
        db.execute("CREATE TABLE IF NOT EXISTS authorization (token TEXT PRIMARY KEY)")
        db.execute("CREATE TABLE IF NOT EXISTS library (scope TEXT PRIMARY KEY, version INTEGER, data TEXT)")
        current = db.execute("SELECT token FROM authorization").fetchone()
        if current:
            if secret:
                raise ValueError("This relay is already paired")
            return current[0]
        if not secret:
            raise ValueError("Initialize this relay first with --init")
        token = encode(hashlib.sha256(b"sierus-auth-v1" + secret).digest())
        db.execute("INSERT INTO authorization VALUES (?)", (token,))
        return token


class Relay(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def reply(self, status, body=b""):
        self.send_response(status)
        self.send_header("Content-Type", "application/json" if body.startswith(b"{") else "text/plain")
        self.send_header("Cache-Control", "no-store")
        self.send_header("Access-Control-Allow-Origin", "*")
        self.send_header("Access-Control-Allow-Methods", "GET, POST, OPTIONS")
        self.send_header("Access-Control-Allow-Headers", "Authorization, X-Sierus-Scope, Content-Type")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        if body:
            self.wfile.write(body)

    def do_OPTIONS(self):
        self.reply(204)

    def do_GET(self):
        if self.path != "/v1":
            return self.reply(404)
        if not hmac.compare_digest(self.headers.get("Authorization", "").encode(), self.server.auth):
            return self.reply(401)
        scope = self.headers.get("X-Sierus-Scope", "")
        if not re.fullmatch(r"[a-zA-Z0-9_-]{43}", scope):
            return self.reply(400)
        try:
            with sqlite3.connect(self.server.db_path, timeout=2) as db:
                if self.command == "POST":
                    size = int(self.headers.get("Content-Length", "0"))
                    if not 0 < size <= LIMIT:
                        return self.reply(413)
                    self.connection.settimeout(4)
                    msg = json.loads(self.rfile.read(size))
                    blob = msg["data"]
                    version = msg["version"]
                    if (type(version) is not int or version < 0 or not isinstance(blob, str)
                            or not re.fullmatch(r"[A-Za-z0-9_-]{38,700000}", blob)):
                        return self.reply(400)
                    db.execute("BEGIN IMMEDIATE")
                    old = db.execute("SELECT version FROM library WHERE scope=?", (scope,)).fetchone()
                    if (old or (0,))[0] != version:
                        return self.reply(409)
                    if not old and db.execute("SELECT COUNT(*) FROM library").fetchone()[0] >= 128:
                        return self.reply(507)
                    db.execute("INSERT OR REPLACE INTO library VALUES (?, ?, ?)", (scope, version + 1, blob))
                    db.commit()
                    return self.reply(200, b"ok")
                row = db.execute("SELECT version, data FROM library WHERE scope=?", (scope,)).fetchone()
                version, data = row or (0, "")
                self.reply(200, json.dumps({"version": version, "data": data}).encode())
        except (ValueError, KeyError, TypeError, RecursionError, TimeoutError):
            self.reply(400)
        except sqlite3.Error:
            self.reply(503)

    do_POST = do_GET


def serve(path, port):
    token = database(path, None)
    with ThreadingHTTPServer(("127.0.0.1", port), Relay) as server:
        server.db_path = path
        server.auth = ("Bearer " + token).encode()
        print(server.server_port, flush=True)
        server.serve_forever()


if __name__ == "__main__":
    os.umask(0o077)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--db", required=True, help="Private database outside the web root")
    parser.add_argument("--port", type=int, default=8791)
    parser.add_argument("--init", action="store_true", help="Create a household and show its pairing code once")
    args = parser.parse_args()
    if args.init:
        code = secrets.token_bytes(16)
        database(args.db, code)
        print(encode(code))
    else:
        serve(args.db, args.port)
