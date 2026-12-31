#!/usr/bin/env python3
"""Serve the Gecko UI in a normal browser with a mock engine.

For UI work without building Rust: edits to ui/ show up on reload. Nothing here ships
with the app. Usage:

    python3 scripts/ui-preview/preview.py [--port 5173]

Then open http://localhost:5173 .
"""

import argparse
import http.server
import json
import os
import shutil
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
ROOT = os.path.abspath(os.path.join(HERE, "..", ".."))
UI = os.path.join(ROOT, "ui")


def default_settings():
    """Ask the real engine for its defaults so the mock never drifts from them."""
    cargo = shutil.which("cargo") or os.path.expanduser("~/.cargo/bin/cargo")
    try:
        out = subprocess.run(
            [cargo, "run", "-q", "-p", "gecko-cli", "--", "default-settings"],
            cwd=ROOT, capture_output=True, text=True, timeout=600, check=True,
        )
        return json.loads(out.stdout)
    except Exception as exc:  # noqa: BLE001 - preview tool, best effort
        print(f"note: could not get defaults from the engine ({exc}); using a minimal set", file=sys.stderr)
        return None


class Handler(http.server.SimpleHTTPRequestHandler):
    defaults_json = b"null"

    def __init__(self, *args, **kwargs):
        super().__init__(*args, directory=UI, **kwargs)

    def do_GET(self):
        path = self.path.split("?")[0]
        if path in ("/", "/index.html"):
            with open(os.path.join(UI, "index.html"), "rb") as f:
                body = f.read().replace(
                    b'<script type="module" src="js/app.js"></script>',
                    b'<script src="/__preview/mock.js"></script>\n  <script type="module" src="js/app.js"></script>',
                )
            return self._send(body, "text/html")
        if path == "/__preview/mock.js":
            with open(os.path.join(HERE, "mock.js"), "rb") as f:
                return self._send(f.read(), "text/javascript")
        if path == "/__preview/defaults.json":
            return self._send(self.defaults_json, "application/json")
        return super().do_GET()

    def _send(self, body, ctype):
        self.send_response(200)
        self.send_header("Content-Type", ctype)
        self.send_header("Cache-Control", "no-store")
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, *_):
        pass


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--port", type=int, default=5173)
    args = ap.parse_args()
    Handler.defaults_json = json.dumps(default_settings()).encode()
    with http.server.ThreadingHTTPServer(("127.0.0.1", args.port), Handler) as srv:
        print(f"Gecko UI preview on http://localhost:{args.port}  (Ctrl+C to stop)", flush=True)
        srv.serve_forever()


if __name__ == "__main__":
    main()
