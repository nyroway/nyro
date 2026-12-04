"""Run after cargo build -p nyro --bin openlynx. All traffic stays on loopback."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import sqlite3
import tempfile
import threading
from urllib.parse import quote

from mcp_gateway_smoke import REVISION, UPSTREAM, Upstream, request_http, wait
from rust_resource_smoke import port, process

MODEL = "openlynx/team/assistant"
PUBLIC_MODEL = "team/assistant"
VENDOR_KEY = "env.OPENLYNX_SQLITE_FIXTURE"
CLIENT_ERROR = range(400, 500)


class LocalUpstream(Upstream):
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


def exercise(root, upstream):
    listen = port()
    address = f"127.0.0.1:{listen}"
    url = f"http://127.0.0.1:{upstream.server_port}"
    db = root / ".openlynx" / "openlynx.db"
    old_target = "/old/v1/chat/completions"
    new_target = "/new/v1/chat/completions"
    query_secret = "private-query-fixture"
    initial_target = old_target + "?token=" + query_secret
    model_path = "models/" + quote(MODEL, safe="")
    provider = {"id": "openai", "api_key": "sqlite-provider-test-key"}
    model = {"id": MODEL, "api_base": url + initial_target, "api_key": VENDOR_KEY}
    service = {"id": "files", "url": url + "/tools", "api_key": UPSTREAM, "allowed_tools": ["read"]}

    @contextmanager
    def gateway(label, *args, home=root):
        env = {"HOME": str(home), "USERPROFILE": str(home), "OPENLYNX_SQLITE_FIXTURE": "resolved-incorrectly",
               "OPENLYNX_API_KEY": "quick-mode-test-key"}
        with process(root, label, *args, "--listen", address, env=env) as child:
            wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
            yield

    def admin(method, resource, value=None, **options):
        return request(listen, method, "/console/api/v1/" + resource, value, **options)

    def models(key, expect=200):
        return request(listen, "GET", "/v1/models", key=key, expect=expect)

    def chat(key, message="hello", expect=200):
        value = {"model": PUBLIC_MODEL, "messages": [{"role": "user", "content": message}]}
        result = request(listen, "POST", "/v1/chat/completions", value, key=key, expect=expect)
        if expect == 200:
            assert result["model"] == PUBLIC_MODEL
            return result["choices"][0]["message"]["content"]

    with gateway("default"):
        assert db.is_file() and not (db.parent / "client.key").exists()
        for headers in ({"Origin": "https://foreign.invalid"}, {"Host": "foreign.invalid"},
                        {"Origin": "http://127.0.0.1:1"}):
            admin("GET", "keys", headers=headers, expect=CLIENT_ERROR)
            admin("POST", "bootstrap-key", headers=headers, expect=CLIENT_ERROR)
        first = admin("POST", "bootstrap-key", headers={"Origin": "http://" + address}, expect=(200, 201))
        assert first["id"] == "default" and first["key"]
        default_key = first["key"]
        admin("POST", "bootstrap-key", expect=404)
        admin("DELETE", "keys/default", expect=409)
        assert models(default_key)["data"] == []
        for invalid_key in (None, "wrong-key", VENDOR_KEY):
            models(invalid_key, expect=401)

        created = admin("POST", "keys", {"id": "desktop"}, expect=201)
        client = created["key"]
        assert created["id"] == "desktop" and client and client != default_key
        admin("POST", "keys", {"id": "desktop"}, expect=CLIENT_ERROR)
        assert admin("PUT", "keys/desktop", {"id": "desktop"}) == {"id": "desktop"}
        for kind, resource in [("providers", provider), ("models", model), ("mcps", service)]:
            view = admin("POST", kind, resource, expect=201)
            assert view["id"] == resource["id"] and query_secret not in json.dumps(view)
        for kind, path, expected_ids in [("providers", "providers/openai", {"openai"}),
                                         ("models", model_path, {MODEL}), ("mcps", "mcps/files", {"files"}),
                                         ("keys", "keys/desktop", {"default", "desktop"})]:
            collection = admin("GET", kind)
            assert {item["id"] for item in collection} == expected_ids
            detail = admin("GET", path)
            assert detail["id"] in expected_ids
            if kind != "keys":
                assert detail["has_api_key"] is True and "api_key" not in detail
            serialized = json.dumps([collection, detail])
            for secret in (default_key, client, provider["api_key"], VENDOR_KEY, UPSTREAM, query_secret):
                assert secret not in serialized
        assert [entry["id"] for entry in models(client)["data"]] == [PUBLIC_MODEL]
        chat("wrong-key", expect=401)
        view = admin("GET", model_path)
        assert view["api_base"] == url + old_target and view["has_url_query"] is True
        assert admin("PUT", model_path, view) == view
        assert chat(client) == initial_target
        admin("PUT", model_path, {"id": MODEL, "api_base": url + old_target + "?version=2"})
        assert chat(client) == old_target + "?version=2"
        admin("PUT", model_path, {"id": MODEL, "api_base": url + old_target})
        assert chat(client) == old_target
        admin("PUT", "providers/openai", {"id": "openai"})
        mcp(listen, None, expect=401)
        assert [tool["name"] for tool in mcp(listen, client)["result"]["tools"]] == ["read"]
        mcp(listen, client, "tools/call", "stream", expect=403)
        admin("PUT", "mcps/files", {"id": "files", "url": service["url"], "allowed_tools": ["read", "stream"]})
        assert [tool["name"] for tool in mcp(listen, client)["result"]["tools"]] == ["read", "stream"]

        with ThreadPoolExecutor(max_workers=1) as pool:
            held = pool.submit(chat, client, "hold")
            try:
                assert upstream.started.wait(5), "request did not reach the original target"
                admin("PUT", model_path, {"id": MODEL, "api_base": url + new_target})
                assert chat(client) == new_target
                assert not held.done(), "original request finished before the upstream released it"
            finally:
                upstream.release.set()
            assert held.result() == old_target
        invalid = {"id": MODEL, "api_base": url + "/unknown-endpoint?token=" + query_secret, "api_key": VENDOR_KEY}
        error = admin("PUT", model_path, invalid, expect=CLIENT_ERROR)["error"]
        assert error["code"] and any(word in error["message"].lower() for word in ("api_base", "url", "endpoint"))
        assert all(secret not in json.dumps(error) for secret in (query_secret, VENDOR_KEY))
        assert admin("GET", "models/" + MODEL)["api_base"] == url + new_target
        assert chat(client) == new_target

    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as connection:
        tables = {row[0] for row in connection.execute("SELECT name FROM sqlite_schema WHERE type='table'")}
        assert {"providers", "models", "mcps", "keys"} <= tables
        assert connection.execute("PRAGMA application_id").fetchone()[0] == 0x4F4C5958
        assert connection.execute("PRAGMA user_version").fetchone()[0] >= 1
    for path in db.parent.glob(db.name + "*"):
        data = path.read_bytes()
        assert all(key.encode() not in data for key in (default_key, client)), "plaintext client key in SQLite"

    # A different home makes ignoring the explicit database path observable.
    other_home = root / "other-home"
    other_home.mkdir()
    with gateway("database-restart", "--database", str(db), home=other_home):
        admin("POST", "bootstrap-key", expect=404)
        assert chat(client) == new_target and chat(default_key) == new_target
        assert mcp(listen, client, "tools/call", "read")["result"]["structuredContent"] == [1, 2]
        assert [tool["name"] for tool in mcp(listen, client)["result"]["tools"]] == ["read", "stream"]
        service_without_key = dict(service, api_key=None, url=url + "/no-token")
        assert admin("PUT", "mcps/files", service_without_key)["has_api_key"] is False
        assert mcp(listen, client, "tools/call", "read")["result"]["structuredContent"] == [1, 2]
        for path in ("keys/desktop", model_path, "mcps/files", "providers/openai"):
            admin("DELETE", path, expect=204)
            admin("GET", path, expect=404)
        models(client, expect=401)
        assert models(default_key)["data"] == []
        mcp(listen, default_key, expect=404)
        admin("DELETE", "keys/default", expect=CLIENT_ERROR)
    assert not (other_home / ".openlynx" / "openlynx.db").exists()
    with gateway("default-restart", "serve"):
        admin("POST", "bootstrap-key", expect=404)
        models(client, expect=401)
        assert models(default_key)["data"] == []
        for kind in ("models", "mcps", "providers"):
            assert admin("GET", kind) == []

    config = root / "gateway.yaml"
    config.write_text(f"models: [{{id: quick, api_base: {url}{new_target}, api_key: quick-mode-test-key}}]\n")
    for label, args in [("yaml", ["--config", str(config)]),
                        ("quick", ["--model", "quick", "--api-base", url + new_target])]:
        with gateway(label, *args):
            admin("GET", "keys", expect=404)
            admin("POST", "bootstrap-key", expect=404)
            models(default_key, expect=401)
            file_key = (db.parent / "client.key").read_text().strip()
            assert [entry["id"] for entry in models(file_key)["data"]] == ["quick"]

    unclaimed = str(other_home / "unclaimed.db")
    with gateway("unclaimed", "--database", unclaimed, home=other_home):
        assert admin("GET", "keys") == [{"id": "default"}]
    with gateway("reissue", "serve", "--database", unclaimed, home=other_home):
        admin("POST", "bootstrap-key", expect=404)
        replacement = admin("POST", "keys", {"id": "replacement"}, expect=201)
        assert models(replacement["key"])["data"] == []

    with gateway("renamed-bootstrap", "--database", str(other_home / "rename.db"), home=other_home):
        for invalid_id in (".", "..", "é" * 1025):
            admin("POST", "keys", {"id": invalid_id}, expect=CLIENT_ERROR)
        at_limit = "é" * 1024
        admin("PUT", "keys/default", {"id": at_limit})
        assert admin("GET", "keys/" + quote(at_limit, safe="")) == {"id": at_limit}
        renamed = admin("POST", "bootstrap-key")
        assert renamed["id"] == at_limit and models(renamed["key"])["data"] == []
        admin("POST", "bootstrap-key", expect=404)
    with gateway("rotated-bootstrap", "--database", str(other_home / "rotate.db"), home=other_home):
        admin("PUT", "keys/default", {"id": "default", "key": "rotated-bootstrap-test-key"})
        admin("POST", "bootstrap-key", expect=404)
        assert models("rotated-bootstrap-test-key")["data"] == []


def main():
    with tempfile.TemporaryDirectory(prefix="openlynx-sqlite-") as directory, \
            ThreadingHTTPServer(("127.0.0.1", 0), LocalUpstream) as upstream:
        upstream.started = threading.Event()
        upstream.release = threading.Event()
        thread = threading.Thread(target=upstream.serve_forever, daemon=True)
        thread.start()
        try:
            exercise(Path(directory), upstream)
        finally:
            upstream.release.set()
            upstream.shutdown()
            thread.join()
    print("OpenLynx personal SQLite gateway smoke passed")


if __name__ == "__main__":
    main()
