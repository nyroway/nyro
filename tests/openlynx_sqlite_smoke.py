"""Run after cargo build -p nyro --bin openlynx. All traffic stays on loopback."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import closing, contextmanager
from html.parser import HTMLParser
from http.client import HTTPConnection
from http.server import ThreadingHTTPServer
import json
from pathlib import Path
import sqlite3
import subprocess
import tempfile
import threading
from urllib.parse import quote

from mcp_gateway_smoke import RESULT, REVISION, UPSTREAM, Upstream, request_http, wait
from rust_resource_smoke import BINARY, port, process

MODEL = "openlynx/team/assistant"
PUBLIC_MODEL = "team/assistant"
VENDOR_KEY = "env.OPENLYNX_SQLITE_FIXTURE"
CLIENT_ERROR = range(400, 500)


class ConsoleAssets(HTMLParser):
    def __init__(self):
        super().__init__()
        self.scripts = []
        self.styles = []

    def handle_starttag(self, tag, attrs):
        attrs = dict(attrs)
        if tag == "script" and attrs.get("type") == "module":
            self.scripts.append(attrs["src"])
        if tag == "link" and attrs.get("rel") == "stylesheet":
            self.styles.append(attrs["href"])


def check_console(listen):
    status, mime, page = request_http(listen, "GET", "/console/")
    assert (status, mime.split(";")[0]) == (200, "text/html"), (status, mime)
    assets = ConsoleAssets()
    assets.feed(page.decode())
    assert assets.scripts and assets.styles
    for url in assets.scripts + assets.styles:
        assert url.startswith("/console/assets/")
        code, mime, content = request_http(listen, "GET", url)
        assert code == 200 and content and ("javascript" in mime if url in assets.scripts else "text/css" in mime)
    for subpage in ("models", "models/providers", "mcps", "keys", "logs?kind=mcp", "settings"):
        assert request_http(listen, "GET", "/console/" + subpage) == (200, "text/html; charset=utf-8", page)
    for path in ("/console/assets/missing.js", "/console/unknown"):
        assert request_http(listen, "GET", path)[0] == 404
    for path in ("/console/", "/console/logs", assets.scripts[0]):
        assert request_http(listen, "GET", path, headers={"Host": "foreign.invalid"})[0] == 403
    status, mime, _ = request_http(listen, "GET", "/console/api/v1/logs?kind=unknown")
    assert status == 400 and "application/json" in mime
    assert request_http(listen, "GET", "/console/api/v1/provider-catalog/refresh")[0] == 405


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


def exercise_password(root):
    listen = port()
    db = root / "console.db"
    path = "/console/api/v1/"

    @contextmanager
    def gateway(label):
        with process(root, label, "--database", str(db), "--listen", f"127.0.0.1:{listen}",
                     env={"HOME": str(root), "USERPROFILE": str(root)}) as child:
            wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
            yield

    def api(method, resource, value=None, cookie=None, **options):
        return request(listen, method, path + resource, value,
                       headers={"Cookie": cookie} if cookie else {}, **options)

    def login(password):
        with closing(HTTPConnection("127.0.0.1", listen, timeout=10)) as connection:
            connection.request("POST", path + "session", json.dumps({"password": password}),
                               {"Content-Type": "application/json"})
            response = connection.getresponse()
            assert response.status == 200 and json.load(response) == {"password_set": True, "authenticated": True}
            cookie = response.getheader("Set-Cookie")
            assert all(attr in cookie for attr in ("HttpOnly", "SameSite=Strict", "Path=/console/api/v1"))
            assert response.getheader("Cache-Control") == "no-store"
            return cookie.split(";", 1)[0]

    with gateway("password"):
        assert api("GET", "session") == {"password_set": False, "authenticated": False}
        client = api("POST", "key-secret", {"id": "default"})["key"]
        api("PUT", "password", {"new_password": ""}, expect=400)
        api("PUT", "password", {"new_password": "x" * 17000}, expect=413)
        with ThreadPoolExecutor(max_workers=2) as pool:
            first_writes = [pool.submit(api, "PUT", "password", {"new_password": "first-local-password"},
                                        expect=(204, 401)) for _ in range(2)]
            results = [attempt.result() for attempt in first_writes]
        assert results.count(None) == 1 and any(r and r["error"]["code"] == "login_required" for r in results)
        assert api("GET", "session") == {"password_set": True, "authenticated": False}
        for method, resource, body in [
                ("GET", "models", None), ("GET", "logs/summary", None), ("GET", "provider-catalog", None),
                ("POST", "provider-catalog/refresh", None),
                ("POST", "key-secret", {"id": "default"}), ("PUT", "settings", {"log_retention_days": 42}),
                ("DELETE", "keys/default", None), ("PUT", "password", {"new_password": "ignored"})]:
            assert api(method, resource, body, expect=401)["error"]["code"] == "login_required"
        api("GET", "keys", key=client, expect=401)
        assert request(listen, "GET", "/v1/models", key=client)["data"] == []
        assert api("POST", "session", {"password": "wrong"}, expect=401)["error"]["code"] == "invalid_credentials"
        first = login("first-local-password")
        second = login("first-local-password")
        assert first != second and api("GET", "keys", cookie=first) == [{"id": "default"}]
        api("DELETE", "session", cookie=first, expect=204)
        api("GET", "settings", cookie=first, expect=401)
        assert api("GET", "session", cookie=second)["authenticated"]
        api("PUT", "password", {"new_password": "ignored"}, second, expect=403)
        assert api("PUT", "password", {"new_password": "ignored", "current_password": "wrong"}, second,
                   expect=403)["error"]["code"] == "invalid_current_password"
        third = login("first-local-password")
        api("PUT", "password", {"new_password": "second-local-password", "current_password": "first-local-password"},
            second, expect=204)
        for cookie in (second, third):
            api("GET", "settings", cookie=cookie, expect=401)
        api("POST", "session", {"password": "first-local-password"}, expect=401)
        last = login("second-local-password")
        assert api("GET", "settings", cookie=last) == {"log_retention_days": 7}
        request(listen, "GET", "/v1/models", headers={"Cookie": last}, expect=401)
        request(listen, "GET", path + "settings", headers={"Cookie": last, "Origin": "http://foreign.invalid"},
                expect=403)
    with gateway("password-restart"):
        api("GET", "settings", cookie=last, expect=401)
        assert api("GET", "settings", cookie=login("second-local-password")) == {"log_retention_days": 7}
    subprocess.run([BINARY, "console", "passwd", "--clear", "--database", db], check=True, capture_output=True)
    with gateway("password-cleared"):
        assert api("GET", "session", cookie=last) == {"password_set": False, "authenticated": False}
        assert api("POST", "key-secret", {"id": "default"})["key"] == client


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

    def reveal(key_id, **options):
        return admin("POST", "key-secret", {"id": key_id}, **options)

    def chat(key, message="hello", expect=200):
        value = {"model": PUBLIC_MODEL, "messages": [{"role": "user", "content": message}]}
        result = request(listen, "POST", "/v1/chat/completions", value, key=key, expect=expect)
        if expect == 200:
            assert result["model"] == PUBLIC_MODEL
            return result["choices"][0]["message"]["content"]

    with gateway("default"):
        assert db.is_file() and not (db.parent / "client.key").exists()
        check_console(listen)
        assert admin("GET", "logs") == []
        assert admin("GET", "settings") == {"log_retention_days": 7}
        assert admin("PUT", "settings", {"log_retention_days": 14}) == {"log_retention_days": 14}
        for invalid in ({"log_retention_days": 0}, {"console_password_hash": "private"}, {"provider_catalog": "[]"}):
            admin("PUT", "settings", invalid, expect=400)
        for query in ("kind=other", "before=0", "limit=0", "limit=201"):
            admin("GET", "logs?" + query, expect=400)
        for headers in ({"Origin": "https://foreign.invalid"}, {"Host": "foreign.invalid"},
                        {"Origin": "http://127.0.0.1:1"}):
            admin("GET", "keys", headers=headers, expect=CLIENT_ERROR)
            reveal("default", headers=headers, expect=403)
            admin("POST", "provider-catalog/refresh", headers=headers, expect=403)
        first = reveal("default", headers={"Origin": "http://" + address})
        assert first["id"] == "default" and first["key"]
        default_key = first["key"]
        assert reveal("default") == first
        reveal("unknown", expect=404)
        admin("GET", "key-secret", expect=405)
        admin("POST", "key-secret", {"id": "default", "all": True}, expect=422)
        admin("DELETE", "keys/default", expect=409)
        assert models(default_key)["data"] == []
        for invalid_key in (None, "wrong-key", VENDOR_KEY):
            models(invalid_key, expect=401)

        created = admin("POST", "keys", {"id": "desktop"}, expect=201)
        assert created == {"id": "desktop"}
        client = reveal("desktop")["key"]
        assert client and client != default_key
        admin("POST", "keys", {"id": "desktop"}, expect=CLIENT_ERROR)
        assert admin("PUT", "keys/desktop", {"id": "desktop"}) == {"id": "desktop"}
        for kind, resource in [("providers", provider), ("models", model), ("mcps", service)]:
            view = admin("POST", kind, resource, expect=201)
            assert view["id"] == resource["id"] and query_secret not in json.dumps(view)
        for path, kind in [("/mcp/files", "mcp"), ("/v1/chat/completions", "llm")]:
            request(listen, "HEAD", path, key=client, expect=405)
            rejected = admin("GET", "logs?kind=" + kind)[0]
            assert (rejected["status"], rejected["outcome"]) == (405, "error"), (path, rejected["outcome"])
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
        admin("PUT", "mcps/files", {"id": "files", "url": service["url"], "allowed_tools": ["read", "stream", "broken"]})
        assert [tool["name"] for tool in mcp(listen, client)["result"]["tools"]] == ["read", "stream", "broken"]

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
        baseline = admin("GET", "logs/summary")["requests"]
        chat(client, "private-usage-fixture")
        assert mcp(listen, client, "tools/call", "broken")["result"]["isError"] is True
        mcp(listen, client, "tools/call", "read")
        history = admin("GET", "logs")
        assert len(history) == baseline + 3
        assert len({row["id"] for row in history}) == len(history)
        assert admin("GET", "logs?before=" + str(history[0]["id"]) + "&limit=1") == history[1:2]
        assert admin("GET", "logs/summary?kind=llm")["total_tokens"] == 6
        assert admin("GET", "logs/summary?kind=mcp")["total_tokens"] is None
        llm = admin("GET", "logs?kind=llm")[0]
        assert (llm["model"], llm["protocol"], llm["outcome"], llm["input_tokens"], llm["output_tokens"]) == (PUBLIC_MODEL, "openai_chat", "complete", 4, 2)
        assert any(r["usage_state"] == "missing" and r["total_tokens"] is None for r in history if r["kind"] == "llm")
        tool = admin("GET", "logs?kind=mcp")[0]
        assert (tool["service"], tool["method"], tool["tool"], tool["outcome"]) == ("files", "tools/call", "read", "complete")
        assert any(r["tool"] == "broken" and r["status"] == 200 and r["outcome"] == "tool_error" for r in history if r["kind"] == "mcp")
        for secret in (client, default_key, VENDOR_KEY, UPSTREAM, query_secret, "private-usage-fixture", RESULT):
            assert secret not in json.dumps(history)
        admin("GET", "logs", headers={"Origin": "https://foreign.invalid"}, expect=403)
        admin("PUT", "settings", {"log_retention_days": 1}, headers={"Origin": "https://foreign.invalid"}, expect=403)

    with closing(sqlite3.connect(db.as_uri() + "?mode=ro", uri=True)) as connection:
        tables = {row[0] for row in connection.execute("SELECT name FROM sqlite_schema WHERE type='table'")}
        assert tables - {"sqlite_sequence"} == {"providers", "models", "mcps", "keys", "logs", "settings"}
        assert connection.execute("PRAGMA application_id").fetchone()[0] == 0x4F4C5958
        assert connection.execute("PRAGMA user_version").fetchone()[0] == 5
        assert dict(connection.execute("SELECT id, secret FROM keys")) == {"default": default_key, "desktop": client}

    # A different home makes ignoring the explicit database path observable.
    other_home = root / "other-home"
    other_home.mkdir()
    with gateway("database-restart", "--database", str(db), "--concurrency", "1", home=other_home):
        assert admin("GET", "settings") == {"log_retention_days": 14}
        assert admin("GET", "logs") == history
        assert reveal("default")["key"] == default_key
        assert reveal("desktop")["key"] == client
        upstream.started.clear()
        upstream.release.clear()
        with ThreadPoolExecutor(max_workers=1) as pool:
            held = pool.submit(chat, client, "hold")
            try:
                assert upstream.started.wait(5)
                chat(client, expect=429)
                mcp(listen, client, expect=429)
                assert admin("GET", "logs/summary")["requests"] == len(history) + 2
                rejected = admin("GET", "logs?limit=2")
                assert [(r["kind"], r["status"]) for r in rejected] == [("mcp", 429), ("llm", 429)]
            finally:
                upstream.release.set()
            assert held.result() == new_target
        assert admin("GET", "logs/summary")["requests"] == len(history) + 3
        assert chat(client) == new_target and chat(default_key) == new_target
        assert mcp(listen, client, "tools/call", "read")["result"]["structuredContent"] == [1, 2]
        assert [tool["name"] for tool in mcp(listen, client)["result"]["tools"]] == ["read", "stream", "broken"]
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
        assert reveal("default")["key"] == default_key
        reveal("desktop", expect=404)
        models(client, expect=401)
        assert models(default_key)["data"] == []
        for kind in ("models", "mcps", "providers"):
            assert admin("GET", kind) == []

    config = root / "gateway.yaml"
    config.write_text(f"models: [{{id: quick, api_base: {url}{new_target}, api_key: quick-mode-test-key}}]\n")
    for label, args in [("yaml", ["--config", str(config)]),
                        ("quick", ["--model", "quick", "--api-base", url + new_target])]:
        with gateway(label, *args):
            for path in ("/console/", "/console/logs", "/console/assets/missing.js"):
                assert request_http(listen, "GET", path)[0] == 404
            admin("GET", "keys", expect=404)
            admin("GET", "logs", expect=404)
            admin("GET", "settings", expect=404)
            admin("GET", "session", expect=404)
            admin("POST", "provider-catalog/refresh", expect=404)
            reveal("default", expect=404)
            models(default_key, expect=401)
            file_key = (db.parent / "client.key").read_text().strip()
            assert [entry["id"] for entry in models(file_key)["data"]] == ["quick"]

    renamed_db = str(other_home / "rename.db")
    with gateway("rename-key", "--database", renamed_db, home=other_home):
        for invalid_id in (".", "..", "é" * 1025):
            admin("POST", "keys", {"id": invalid_id}, expect=CLIENT_ERROR)
        at_limit = "é" * 1024
        original = reveal("default")["key"]
        admin("PUT", "keys/default", {"id": at_limit})
        assert admin("GET", "keys/" + quote(at_limit, safe="")) == {"id": at_limit}
        reveal("default", expect=404)
        assert reveal(at_limit) == {"id": at_limit, "key": original}
    with gateway("rotate-key", "--database", renamed_db, home=other_home):
        assert reveal(at_limit)["key"] == original
        assert admin("PUT", "keys/" + quote(at_limit, safe=""), {"id": "editor", "rotate": True}) == {"id": "editor"}
        replacement = reveal("editor")["key"]
        assert replacement != original and reveal("editor")["key"] == replacement
        reveal(at_limit, expect=404)
        models(original, expect=401)
        assert models(replacement)["data"] == []


def main():
    with tempfile.TemporaryDirectory(prefix="openlynx-sqlite-") as directory, \
            ThreadingHTTPServer(("127.0.0.1", 0), LocalUpstream) as upstream:
        upstream.started = threading.Event()
        upstream.release = threading.Event()
        thread = threading.Thread(target=upstream.serve_forever, daemon=True)
        thread.start()
        try:
            exercise_password(Path(directory))
            exercise(Path(directory), upstream)
        finally:
            upstream.release.set()
            upstream.shutdown()
            thread.join()
    print("OpenLynx personal SQLite gateway smoke passed")


if __name__ == "__main__":
    main()
