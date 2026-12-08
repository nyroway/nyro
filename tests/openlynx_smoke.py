"""Loopback gateway processes and upstreams for OpenLynx acceptance tests."""
from contextlib import contextmanager
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
import json
import os
from pathlib import Path
import socket
import subprocess
import threading
import time

DEBUG_BINARY = Path(__file__).resolve().parents[1] / "target/debug" / ("openlynx.exe" if os.name == "nt" else "openlynx")
BINARY = Path(os.getenv("OPENLYNX_BINARY", DEBUG_BINARY)).resolve()
UPSTREAM = "mcp-upstream-sensitive-marker"
RESULT = "mcp-tool-result-sensitive-marker"
REVISION = "2026-07-28"

MODEL = "openlynx/team/assistant"
PUBLIC_MODEL = "team/assistant"
VENDOR_KEY = "env.OPENLYNX_SQLITE_FIXTURE"


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def request_http(port, method, path, value=None, headers=None):
    connection = HTTPConnection("127.0.0.1", port, timeout=8)
    try:
        connection.request(method, path, None if value is None else json.dumps(value), headers or {})
        response = connection.getresponse()
        return response.status, response.getheader("Content-Type", ""), response.read()
    finally:
        connection.close()


def wait(predicate, process=None):
    deadline = time.monotonic() + 10
    while time.monotonic() < deadline:
        if process is not None and process.poll() is not None:
            raise AssertionError(f"openlynx exited: {process.returncode}")
        try:
            if predicate():
                return
        except (ConnectionError, OSError):
            pass
        time.sleep(0.03)
    raise AssertionError("timed out waiting for state")


def gateway_environment(directory, **overrides):
    env = {k: v for k, v in os.environ.items() if not k.startswith("OPENLYNX_") and k != "RUST_LOG"}
    return {**env, "HOME": str(directory), "USERPROFILE": str(directory), **overrides}


@contextmanager
def process(directory, name, *args, env=None, binary=BINARY, stdout=None, stderr=None):
    with open(directory / f"{name}.log", "wb") as log:
        child = subprocess.Popen([str(binary), *args], stdout=log if stdout is None else stdout,
                                 stderr=log if stderr is None else stderr,
                                 env=gateway_environment(directory, **(env or {})))
        try:
            yield child
            assert child.poll() is None, f"{name} exited early; inspect {log.name}"
        finally:
            running = child.poll() is None
            if running:
                child.terminate()
                try:
                    child.wait(timeout=12)
                except subprocess.TimeoutExpired:
                    child.kill()
                    child.wait()
                    raise AssertionError(f"{name} failed to drain")
            if child.returncode and (not running or os.name != "nt"):
                raise AssertionError(f"{name} exited {child.returncode}: {Path(log.name).read_text()}")


@contextmanager
def local_upstream(handler):
    with ThreadingHTTPServer(("127.0.0.1", 0), handler) as upstream:
        thread = threading.Thread(target=upstream.serve_forever, daemon=True)
        thread.start()
        try:
            yield upstream
        finally:
            upstream.shutdown()
            thread.join()


class MCPUpstream(BaseHTTPRequestHandler):
    calls = []
    lock = threading.Lock()

    def log_message(self, *_):
        pass

    def do_POST(self):
        value = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if self.path == "/v1/chat/completions":
            result = {"id": "chat", "object": "chat.completion", "created": 1, "model": "example",
                      "choices": [{"index": 0, "message": {"role": "assistant", "content": "hello"}, "finish_reason": "stop"}],
                      "usage": {"prompt_tokens": 1, "completion_tokens": 1, "total_tokens": 2}}
        else:
            expected = None if self.path == "/no-token" else f"Bearer {UPSTREAM}"
            assert self.headers.get("Authorization") == expected
            assert self.headers["MCP-Protocol-Version"] == REVISION
            method = value["method"]
            assert self.headers["Mcp-Method"] == method
            assert value["params"]["_meta"]["io.modelcontextprotocol/clientInfo"]["name"] == "openlynx"
            if method == "server/discover":
                result = {"resultType": "complete", "supportedVersions": [REVISION], "capabilities": {"tools": {}}, "ttlMs": 0, "cacheScope": "private"}
            elif method == "tools/list":
                names = ["read", "stream", "drop", "broken"] if value["params"].get("cursor") else ["hidden"]
                result = {"tools": [{"name": name, "inputSchema": {"type": "object"}} for name in names]}
                if names == ["hidden"]:
                    result["nextCursor"] = "next-page"
            elif method == "tools/call":
                with self.lock:
                    self.calls.append((self.path, value["params"]["name"]))
                if value["params"]["name"] == "drop":
                    self.connection.shutdown(socket.SHUT_RDWR)
                    self.connection.close()
                    return
                result = {"resultType": "complete", "content": [{"type": "text", "text": RESULT}], "structuredContent": [1, 2]}
                if value["params"]["name"] == "broken":
                    result["isError"] = True
            else:
                raise AssertionError(method)
            result = {"jsonrpc": "2.0", "id": value["id"], "result": result}
        body = json.dumps(result).encode()
        stream = ((value.get("method") == "tools/call" and value["params"]["name"] == "stream")
                  or (value.get("method") == "tools/list" and value["params"].get("cursor") == "progress-page"))
        if stream:
            token = value["params"]["_meta"]["progressToken"]
            events = [
                {"jsonrpc": "2.0", "method": "notifications/progress", "params": {"progressToken": t, "progress": n, "total": 2}}
                for t, n in [("unrelated-upstream-token", 0), (token, 1), (token, 2)]
            ]
            body = b"".join(b"data: " + json.dumps(event).encode() + b"\n\n" for event in [*events, result])
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream" if stream else "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        for start in range(0, len(body), 7):
            self.wfile.write(body[start:start + 7])
            self.wfile.flush()


class LocalUpstream(MCPUpstream):
    def do_POST(self):
        if not self.path.partition("?")[0].endswith("/v1/chat/completions"):
            return super().do_POST()
        if self.headers.get("Authorization") != f"Bearer {VENDOR_KEY}":
            return self.send_error(401)
        value = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        if value["messages"][0]["content"] == "hold":
            self.server.started.set()
            if not self.server.release.wait(8):
                return self.send_error(504)
        result = {"id": "chat", "object": "chat.completion", "created": 1, "model": value["model"],
                  "choices": [{"index": 0, "message": {"role": "assistant", "content": self.path},
                               "finish_reason": "stop"}]}
        if value["messages"][0]["content"] == "private-usage-fixture":
            result["usage"] = {"prompt_tokens": 4, "completion_tokens": 2, "total_tokens": 6}
        elif value["messages"][0]["content"] == "zero-usage-fixture":
            result["usage"] = {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}
        data = json.dumps(result).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def request(listen, method, path, value=None, *, key=None, headers=None, expect=200):
    headers = {"Content-Type": "application/json", **(headers or {})}
    if key is not None:
        headers["Authorization"] = f"Bearer {key}"
    status, mime, body = request_http(listen, method, path, value, headers)
    expected = (expect,) if isinstance(expect, int) else expect
    assert status in expected, f"{method} {path} returned {status}, expected {expected}"
    return json.loads(body) if body and "application/json" in mime else None


def mcp(listen, key, method="tools/list", name=None, expect=200):
    params = {"_meta": {"io.modelcontextprotocol/protocolVersion": REVISION,
                        "io.modelcontextprotocol/clientInfo": {"name": "sqlite-smoke", "version": "1"},
                        "io.modelcontextprotocol/clientCapabilities": {}}}
    headers = {"Accept": "application/json, text/event-stream", "Mcp-Method": method,
               "MCP-Protocol-Version": REVISION}
    if method == "tools/list":
        params["cursor"] = "next-page"
    else:
        params.update(name=name, arguments={})
        headers["Mcp-Name"] = name
    return request(listen, "POST", "/mcp/files", {"jsonrpc": "2.0", "id": 1, "method": method, "params": params},
                   key=key, headers=headers, expect=expect)
