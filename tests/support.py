"""Standard-library tools for exercising a real Afterturn service."""
from __future__ import annotations

import json
import os
from pathlib import Path
import signal
import subprocess
import threading
import time
from urllib.error import HTTPError
from urllib.parse import urlencode
from urllib.request import ProxyHandler, Request, build_opener

ROOT = Path(__file__).resolve().parents[1]
BIN = Path(os.environ.get("AFTERTURN_BIN", ROOT / "target/debug/afterturn")).resolve()
if "AFTERTURN_BIN" not in os.environ:
    # Build first, so a binary left from an older checkout is never tested.
    subprocess.run(["cargo", "build", "--locked", "--quiet"], cwd=ROOT, check=True)
OPENER = build_opener(ProxyHandler({}))


def cli(*args: str | Path) -> str:
    result = subprocess.run([BIN, *args], text=True, capture_output=True, check=True)
    return result.stdout


def git(root: Path, *args: str) -> None:
    subprocess.run(["git", "-C", str(root), *args], check=True, capture_output=True)


def create_repo(root: Path) -> None:
    root.mkdir()
    git(root, "init", "-b", "main")
    (root / "readme.md").write_text("# Synthetic checkout\n")
    git(root, "add", "readme.md")
    git(root, "-c", "user.name=Afterturn Fixture", "-c", "user.email=fixture@example.test",
        "commit", "-m", "Seed fixture")


def request_bytes(url: str, body=None, headers=None):
    data = None
    if body is not None:
        data = json.dumps(body).encode()
    with OPENER.open(Request(url, data=data, headers=headers or {}), timeout=30) as result:
        return result.status, result.headers, result.read()


def request(url: str, body=None, headers=None):
    status, response_headers, raw = request_bytes(url, body, headers)
    return status, response_headers, raw.decode()


def api(url: str, route: str, **query):
    return json.loads(request(url + "/api" + route + ("?" + urlencode(query) if query else ""))[2])


def eventually(check, seconds=25):
    until = time.monotonic() + seconds
    error = None
    while time.monotonic() < until:
        try:
            result = check()
            if result:
                return result
        except (HTTPError, OSError, RuntimeError) as exc:
            error = exc
        time.sleep(0.25)
    raise AssertionError(f"Condition was not met: {error}")


class Instance:
    def __init__(self, vault: Path, port: int = 0):
        self.vault = vault
        self.port = port
        self.process = None
        self.url = None
        self.logs = vault.parent / f"{vault.name}-afterturn.log"

    def __enter__(self):
        with self.logs.open("w") as log:
            self.process = subprocess.Popen(
                [BIN, "serve", "--vault", self.vault, "--port", str(self.port),
                 "--web-dist", str(ROOT / "web/dist")],
                stdout=subprocess.PIPE, stderr=log, text=True,
            )
        lines = []
        reader = threading.Thread(target=lambda: lines.append(self.process.stdout.readline()), daemon=True)
        reader.start()
        reader.join(125)
        if not lines or not lines[0].startswith("Afterturn at "):
            self.__exit__(None, None, None)
            raise RuntimeError("Afterturn failed to start:\n" + self.logs.read_text()[-6000:])
        self.url = lines[0].split()[2]
        return self

    def __exit__(self, *_):
        if self.process and self.process.poll() is None:
            self.process.send_signal(signal.SIGINT)
            try:
                self.process.wait(timeout=12)
            except subprocess.TimeoutExpired:
                self.process.terminate()
                self.process.wait(timeout=8)
        if self.process and self.process.stdout:
            self.process.stdout.close()


class Mcp:
    def __init__(self, url: str, name: str):
        self.endpoint = url + "/mcp"
        self.headers = {"Content-Type": "application/json", "Accept": "application/json, text/event-stream"}
        self.serial = 0
        response = self.rpc("initialize", {
            "protocolVersion": "2025-11-25", "capabilities": {},
            "clientInfo": {"name": name, "version": "1"},
        })
        self.headers["Mcp-Protocol-Version"] = response["protocolVersion"]
        self.rpc("notifications/initialized", notification=True)

    def rpc(self, method: str, params=None, notification: bool = False):
        self.serial += 1
        msg = {"jsonrpc": "2.0", "method": method}
        if params is not None:
            msg["params"] = params
        if not notification:
            msg["id"] = self.serial
        _, headers, raw = request(self.endpoint, msg, self.headers)
        if session := headers.get("Mcp-Session-Id"):
            self.headers["Mcp-Session-Id"] = session
        if notification:
            return
        try:
            value = json.loads(raw)
        except ValueError:
            values = [json.loads(line[6:]) for line in raw.splitlines() if line.startswith("data: ") and line[6:].strip()]
            value = next(row for row in values if row.get("id") == self.serial)
        if "error" in value:
            raise RuntimeError(str(value["error"]))
        return value["result"]

    def tool_result(self, tool: str, **arguments):
        raw = self.rpc("tools/call", {"name": tool, "arguments": arguments})
        if raw.get("isError"):
            raise RuntimeError(raw["content"][0]["text"])
        return raw

    def call(self, tool: str, **arguments):
        raw = self.tool_result(tool, **arguments)
        if "structuredContent" in raw:
            return raw["structuredContent"]
        return json.loads(raw["content"][0]["text"])
