"""Exercise OpenLynx MCP with local upstreams. Run after cargo build -p nyro --bin openlynx."""
import copy
import http.client
import json
import os
from pathlib import Path
import socket
import subprocess
import tempfile
import threading
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

CLIENT = "mcp-client-sensitive-marker"
UPSTREAM = "mcp-upstream-sensitive-marker"
RESULT = "mcp-tool-result-sensitive-marker"
ADMIN = "mcp-admin-test-secret"
REVISION = "2026-07-28"


def port():
    with socket.socket() as sock:
        sock.bind(("127.0.0.1", 0))
        return sock.getsockname()[1]


def request_http(port, method, path, value=None, headers=None):
    connection = http.client.HTTPConnection("127.0.0.1", port, timeout=8)
    try:
        connection.request(method, path, None if value is None else json.dumps(value), headers or {})
        response = connection.getresponse()
        return response.status, response.getheader("Content-Type", ""), response.read()
    finally:
        connection.close()


def rpc_messages(mime, body):
    if "text/event-stream" in mime:
        return [json.loads(line[6:]) for line in body.splitlines() if line.startswith(b"data: ")]
    return [json.loads(body)]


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


class Upstream(BaseHTTPRequestHandler):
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


def run():
    upstream = ThreadingHTTPServer(("127.0.0.1", 0), Upstream)
    thread = threading.Thread(target=upstream.serve_forever, daemon=True)
    thread.start()
    try:
        with tempfile.TemporaryDirectory(prefix="nyro-mcp-") as directory:
            root = Path(directory)
            data, admin_port = port(), port()
            listen = f"127.0.0.1:{data}"
            upstream_base = f"http://127.0.0.1:{upstream.server_port}"
            tools = {"one": ["read", "stream", "drop"], "two": ["read"]}
            auth = {"type": "key-auth", "in": "header", "name": "Authorization", "prefix": "Bearer", "secret": UPSTREAM}
            mcp_only = {
                "version": 1,
                "upstreams": [
                    {"id": name, "kind": "mcp", "targets": [
                        {"id": "primary", "transport": "streamable-http", "url": f"{upstream_base}/{name}", "auth": auth}
                    ]} for name in tools
                ],
                "mcps": [{"id": name, "upstream": name, "allowed_tools": allowed} for name, allowed in tools.items()],
                "consumers": [{"id": "client", "credentials": [{"id": "key", "type": "key-auth", "secret": CLIENT}],
                               "grants": {"mcps": list(tools)}}],
            }
            config = copy.deepcopy(mcp_only)
            config["upstreams"].append({"id": "chat", "kind": "llm", "targets": [
                {"id": "primary", "protocol": "openai/chat-completions", "base_url": f"{upstream_base}/v1", "model": "example"}
            ]})
            config["models"] = [{"id": "public", "capability": "chat", "upstream": "chat"}]
            config["consumers"][0]["grants"]["models"] = ["public"]
            path = root / "resources.json"
            token = root / "admin-token"
            token.write_text(ADMIN)
            binary = Path(__file__).resolve().parents[1] / "target/debug/openlynx"
            process = None
            log_path = root / "nyro.log"
            log = log_path.open("wb")

            def start(args, extra_env=None):
                nonlocal process
                process = subprocess.Popen([binary, *args], stdout=log, stderr=log,
                                           env={**os.environ, "RUST_LOG": "nyro=debug,rmcp=trace,rmcp::service=trace",
                                                **(extra_env or {})})
                wait(lambda: request_http(data, "GET", "/readyz")[0] == 200, process)

            def stop():
                nonlocal process
                if process is not None:
                    process.terminate()
                    try:
                        assert process.wait(timeout=10) == 0
                    finally:
                        if process.poll() is None:
                            process.kill()
                            process.wait()
                        process = None

            def mcp(method="tools/call", name="read", server="one", key=CLIENT, cursor=None, progress_token="smoke-progress"):
                meta = {"io.modelcontextprotocol/protocolVersion": REVISION,
                        "io.modelcontextprotocol/clientInfo": {"name": "nyro-smoke", "version": "1"},
                        "io.modelcontextprotocol/clientCapabilities": {}}
                if progress_token is not None:
                    meta["progressToken"] = progress_token
                params = {"_meta": meta}
                headers = {"Content-Type": "application/json",
                           "Accept": "application/json, text/event-stream", "MCP-Protocol-Version": REVISION, "Mcp-Method": method}
                if key is not None:
                    headers["Authorization"] = f"Bearer {key}"
                if method == "tools/call":
                    params.update(name=name, arguments={"query": "smoke"})
                    headers["Mcp-Name"] = name
                if cursor:
                    params["cursor"] = cursor
                return request_http(data, "POST", f"/mcp/{server}", {"jsonrpc": "2.0", "id": 7, "method": method, "params": params}, headers)

            def admin(method="GET", path="/v1/resources", value=None, expected=200):
                status, _, body = request_http(admin_port, method, path, value, {"Authorization": f"Bearer {ADMIN}", "Content-Type": "application/json"})
                assert status == expected, (method, path, status, body)
                return json.loads(body)

            def add_resources(resources):
                for kind in ("upstreams", "models", "mcps", "consumers"):
                    for item in resources.get(kind, []):
                        admin("POST", f"/v1/resources/{kind}", item)

            def chat(key=CLIENT):
                return request_http(data, "POST", "/v1/chat/completions",
                                    {"model": "public", "messages": [{"role": "user", "content": "hello"}]},
                                    {"Authorization": f"Bearer {key}", "Content-Type": "application/json"})

            empty = {"version": 1}
            file_command = ["proxy", "--config", str(path), "--listen", listen]
            try:
                personal_path = root / "personal.yaml"
                personal_command = ["--config", str(personal_path), "--listen", listen]
                personal_env = {"HOME": str(root), "USERPROFILE": str(root), "TEST_MCP_TOKEN": UPSTREAM}
                mcps_yaml = f"""mcps:
  - id: one
    url: {upstream_base}/one
    api_key: env.TEST_MCP_TOKEN
    allowed_tools: [read]
  - id: two
    url: {upstream_base}/no-token
    allowed_tools: [read, stream]
"""
                personal_path.write_text(mcps_yaml)
                start(personal_command, personal_env)
                key = (root / ".openlynx/client.key").read_text().strip()
                assert mcp(key=key)[0] == 200 and mcp(key=None)[0] == 401
                status, _, body = request_http(data, "GET", "/v1/models", headers={"Authorization": f"Bearer {key}"})
                assert status == 200 and json.loads(body)["data"] == []
                stop()

                personal_path.write_text(mcps_yaml + f"""models:
  - id: public
    api_base: {upstream_base}/v1/chat/completions
    api_key: llm-upstream-test-key
keys:
  - id: client
    key: {CLIENT}
""")
                start(personal_command, personal_env)
                status, _, body = chat()
                assert status == 200 and json.loads(body)["choices"][0]["message"]["content"] == "hello"
                for invalid in [key, UPSTREAM]:
                    assert chat(invalid)[0] == 401 and mcp(key=invalid)[0] == 401
                for server, allowed in [("one", ["read"]), ("two", ["read", "stream"])]:
                    status, _, body = mcp(method="tools/list", server=server, cursor="next-page")
                    assert status == 200 and [t["name"] for t in json.loads(body)["result"]["tools"]] == allowed
                    status, _, body = mcp(server=server)
                    assert status == 200 and json.loads(body)["result"]["structuredContent"] == [1, 2]
                before = list(Upstream.calls)
                assert mcp(server="one", name="stream")[0] == 403
                assert mcp(server="two", name="hidden")[0] == 403
                assert mcp(server="missing")[0] == 404
                assert Upstream.calls == before
                for method, token_value in [("tools/call", "client-call"), ("tools/list", 37), ("tools/call", None)]:
                    status, mime, body = mcp(method=method, name="stream", server="two", progress_token=token_value,
                                             cursor="progress-page" if method == "tools/list" else None)
                    assert status == 200
                    events = rpc_messages(mime, body)
                    assert events[-1]["id"] == 7 and "result" in events[-1]
                    assert all(e["method"] == "notifications/progress" for e in events[:-1])
                    assert [(e["params"]["progressToken"], e["params"]["progress"]) for e in events[:-1]] == (
                        [] if token_value is None else [(token_value, 1), (token_value, 2)]
                    ), events
                stop()

                for initial in [empty, mcp_only]:
                    path.write_text(json.dumps(initial))
                    start(file_command)
                    assert chat()[0] == 404
                    status, _, body = request_http(data, "GET", "/v1/models")
                    assert status == 200 and json.loads(body)["data"] == []
                    assert mcp()[0] == (200 if "mcps" in initial else 404)
                    stop()
                path.write_text(json.dumps(config))
                start(file_command)
                for server in ["one", "two"]:
                    status, _, body = mcp(server=server)
                    assert status == 200 and json.loads(body)["result"]["structuredContent"] == [1, 2], body
                assert mcp(name="hidden")[0] == 403
                assert mcp(name="stream", server="two")[0] == 403
                assert mcp(key="wrong")[0] == 401
                status, _, body = mcp(method="tools/list")
                first = json.loads(body)["result"]
                assert status == 200 and first["tools"] == [] and first["nextCursor"] == "next-page"
                _, _, body = mcp(method="tools/list", cursor=first["nextCursor"])
                assert len(json.loads(body)["result"]["tools"]) == 3
                status, mime, body = mcp(name="stream")
                assert status == 200 and "text/event-stream" in mime, (mime, body)
                events = rpc_messages(mime, body)
                assert any(e.get("method") == "notifications/progress" for e in events), events
                assert events[-1]["id"] == 7 and events[-1]["result"]["structuredContent"] == [1, 2]
                status, _, body = mcp(name="drop")
                assert status >= 400 or "error" in json.loads(body)
                assert Upstream.calls.count(("/one", "drop")) == 1
                status, _, body = chat()
                assert status == 200 and json.loads(body)["choices"][0]["message"]["content"] == "hello"
                path.write_text(json.dumps(empty))
                assert chat()[0] == 200 and mcp()[0] == 200
                stop()
                command = ["serve", "--database", str(root / "control.db"), "--admin-listen", f"127.0.0.1:{admin_port}",
                           "--admin-token-file", str(token), "--enable-proxy", "--listen", listen]
                start(command)
                assert chat()[0] == 404 and mcp()[0] == 404
                add_resources(config)
                wait(lambda: chat()[0] == 200 and mcp()[0] == 200, process)
                view = admin()
                assert UPSTREAM not in json.dumps(view) and CLIENT not in json.dumps(view)
                consumer = copy.deepcopy(config["consumers"][0])
                consumer["credentials"][0]["secret"] = "replacement-client"
                admin("PUT", "/v1/resources/consumers/client", consumer)
                wait(lambda: mcp(method="server/discover", key="replacement-client")[0] == 200, process)
                assert mcp()[0] == 401
                service = admin(path="/v1/resources/mcps/one")
                admin("PUT", "/v1/resources/mcps/one", dict(service, upstream="missing"), expected=400)
                assert mcp(key="replacement-client")[0] == 200
                admin("PUT", "/v1/resources/mcps/one", dict(service, allowed_tools=["stream"]))
                wait(lambda: mcp(key="replacement-client")[0] == 403, process)
                stop()
                start(command)
                assert mcp(key="replacement-client")[0] == 403 and mcp(server="two", key="replacement-client")[0] == 200
                for kind in ("consumers", "mcps", "models", "upstreams"):
                    for item in config[kind]:
                        admin("DELETE", f"/v1/resources/{kind}/{item['id']}")
                wait(lambda: chat()[0] == 404 and mcp()[0] == 404, process)
                stop()
                start(command)
                assert chat()[0] == 404 and mcp()[0] == 404
                add_resources(mcp_only)
                wait(lambda: chat()[0] == 404 and mcp()[0] == 200, process)
                stop()
                start(command)
                assert chat()[0] == 404 and mcp()[0] == 200
                stop()
                log.flush()
                logs = log_path.read_text()
                for secret in [CLIENT, UPSTREAM, RESULT, ADMIN, "replacement-client"]:
                    assert secret not in logs, "sensitive data found in logs"
            except Exception:
                log.flush()
                print(log_path.read_text()[-6000:])
                raise
            finally:
                stop()
                log.close()
    finally:
        upstream.shutdown()
        upstream.server_close()
        thread.join(timeout=3)
    print("MCP proxy/serve process smoke passed")


if __name__ == "__main__":
    run()
