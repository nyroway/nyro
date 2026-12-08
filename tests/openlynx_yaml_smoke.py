"""Exercise YAML and quick model startup through the real CLI with one local upstream."""
from contextlib import closing
from http.client import HTTPConnection
from http.server import BaseHTTPRequestHandler
import json
import os
from pathlib import Path
import re
import select
import subprocess
import tempfile

from openlynx_smoke import BINARY, gateway_environment, local_upstream, port, process, request, request_http, wait


CHAT = {
    "chat-completions": {"path": "/v1/chat/completions"},
    "responses": {"path": "/v1/responses"},
    "messages": {"path": "/v1/messages"},
    "generate-content": {"path": "/v1beta/models/{model}:generateContent",
                         "stream": "/v1beta/models/{model}:streamGenerateContent"},
}
EMBEDDING = {"embeddings": {"path": "/v1/embeddings"}}


def read_index(listen):
    with closing(HTTPConnection("127.0.0.1", listen, timeout=8)) as connection:
        connection.request("GET", "/")
        get = connection.getresponse()
        body = get.read()
        connection.request("HEAD", "/")
        head = connection.getresponse()
        for response in (get, head):
            assert response.status == 200, response.status
            assert response.getheader("Content-Type") == "application/json"
            assert response.getheader("Cache-Control") == "no-store", "endpoint index could outlive its startup mode"
            assert response.getheader("Content-Length") == str(len(body))
        assert head.read() == b""
        return json.loads(body)


class Upstream(BaseHTTPRequestHandler):
    def log_message(self, *_args):
        pass

    def do_POST(self):
        assert self.path == "/v1/chat/completions"
        assert self.headers.get("Authorization") == "Bearer upstream-test-secret"
        body = json.loads(self.rfile.read(int(self.headers["Content-Length"])))
        response = {"id": "smoke", "object": "chat.completion", "created": 1, "model": body["model"],
                    "choices": [{"index": 0, "message": {"role": "assistant", "content": "Hello"}, "finish_reason": "stop"}],
                    "usage": {"prompt_tokens": 2, "completion_tokens": 1, "total_tokens": 3}}
        data = json.dumps(response).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)


def check_headless_keys(profile, args, env):
    values = [None, "", "invalid key marker"]
    if os.name == "posix":
        values.append(os.fsdecode(b"invalid key marker\xff"))
    for value in values:
        overrides = {} if value is None else {"OPENLYNX_CLIENT_KEY": value}
        result = subprocess.run([BINARY, *args, "--listen", "127.0.0.1:0"], stdin=subprocess.DEVNULL,
                                capture_output=True, timeout=5, env=gateway_environment(profile, **env, **overrides))
        assert result.returncode != 0
        if value is None:
            assert b"OPENLYNX_CLIENT_KEY" in result.stderr and b"keys" in result.stderr
        else:
            assert b"invalid client key" in result.stderr
        for secret in (b"invalid key marker", b"upstream-test-secret", b"sk-"):
            assert secret not in result.stdout + result.stderr


def read_terminal(fd):
    output = bytearray()
    while select.select([fd], [], [], 0)[0]:
        output.extend(os.read(fd, 4096))
    return bytes(output)


def check_terminal_key(root, args, env, stream, previous, fixed_key=None, endpoints=None, services=()):
    master, slave = os.openpty()
    name = f"terminal-{stream}"
    output = bytearray()
    if endpoints is None:
        endpoints = {"models": "/v1/models", "chat": CHAT}

    def read_address():
        output.extend(read_terminal(master))
        return re.search(rb"^Endpoint index: http://127\.0\.0\.1:(\d+)/\r?$", output, re.MULTILINE)

    try:
        with process(root, name, *args, "--listen", "127.0.0.1:0", env={**env, "RUST_LOG": "off"},
                     **{stream: slave}) as child:
            wait(read_address, child)
            listen = int(read_address().group(1))
            wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
            output.extend(read_terminal(master))
            origin = f"http://127.0.0.1:{listen}"
            assert request(listen, "GET", "/") == {"origin": env.get("OPENLYNX_PUBLIC_ORIGIN", origin),
                                                  "endpoints": endpoints}
            lines = output.decode().splitlines()
            urls = [line.split()[-1] for line in lines if origin in line]
            paths = ["/", "/v1", "/v1/models"]
            paths += [p for group in ("chat", "embedding") for route in endpoints.get(group, {}).values()
                      for p in route.values()]
            paths += ["/mcp/" + service for service in services]
            assert sorted(urls) == sorted(origin + path for path in paths), "incomplete or duplicate terminal endpoints"
            keys = re.findall(rb"^Temporary client key: (sk-[0-9a-f]{64})\r?$", output, re.MULTILINE)
            if fixed_key is None:
                assert len(keys) == 1, "expected one temporary key on the terminal"
                key = keys[0].decode()
            else:
                assert not keys and fixed_key.encode() not in output
                key = fixed_key
            assert b"upstream-test-secret" not in output
            request(listen, "GET", "/v1/models", key=key)
            request(listen, "GET", "/v1/models", key=previous, expect=401)
        assert not read_terminal(master)
        assert not (root / f"{name}.log").read_bytes()
        return key
    finally:
        os.close(master)
        os.close(slave)


def main():
    with tempfile.TemporaryDirectory() as directory, local_upstream(Upstream) as upstream:
        root = Path(directory)
        config = root / "gateway.yaml"
        profile = root / "profile"
        profile.mkdir()
        endpoint = f"http://127.0.0.1:{upstream.server_port}/v1/chat/completions"
        env = dict(HOME=str(profile), USERPROFILE=str(profile), OPENLYNX_API_KEY="upstream-test-secret",
                   OPENLYNX_SMOKE_UPSTREAM_KEY="upstream-test-secret", OPENLYNX_SMOKE_CLIENT_KEY="client-test-secret")
        env_key = "environment-client-test-key"
        background_env = {**env, "OPENLYNX_CLIENT_KEY": env_key}
        for name, args, model, configured_key in [
            ("yaml-explicit", ["serve", "--config", str(config)], "team/my-model", "client-test-secret"),
            ("model-short", ["--model", "my-model", "--api-base", endpoint], "my-model", None),
            ("model-explicit", ["serve", "--model", "openlynx/my-model", "--api-base", endpoint], "my-model", None),
            ("yaml-short", ["--config", str(config)], "my-model", None),
        ]:
            if "--config" in args:
                yaml = f"""models:
  - id: openlynx/{model}
    api_base: {endpoint}
    api_key: env.OPENLYNX_SMOKE_UPSTREAM_KEY
"""
                if configured_key:
                    yaml += "keys: [{id: local, key: env.OPENLYNX_SMOKE_CLIENT_KEY}]\n"
                else:
                    yaml += "keys: []\n"
                config.write_text(yaml)
            listen = port()
            body = {"model": model, "messages": [{"role": "user", "content": "Hello"}]}
            with process(root, name, *args, "--listen", f"127.0.0.1:{listen}", env=background_env) as child:
                wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
                assert read_index(listen) == {
                    "origin": f"http://127.0.0.1:{listen}",
                    "endpoints": {"models": "/v1/models", "chat": CHAT},
                }
                advertised = request(listen, "GET", "/", headers={"Host": "gateway.test:8900",
                                     "X-Forwarded-Proto": "https", "X-Forwarded-Host": "other.test"})
                assert advertised["origin"] == "http://gateway.test:8900"
                client = configured_key or env_key
                for key in (None, "wrong-key", "upstream-test-secret", env_key if configured_key else "client-test-secret"):
                    request(listen, "GET", "/v1/models", key=key, expect=401)
                    request(listen, "POST", "/v1/chat/completions", body, key=key, expect=401)
                models = request(listen, "GET", "/v1/models", key=client)
                assert [(m["id"], m["owned_by"]) for m in models["data"]] == [(model, "OpenLynx")]
                if "--config" in args:
                    config.write_text("invalid YAML after startup: [")
                response = request(listen, "POST", "/v1/chat/completions", body, key=client)
                assert response["model"] == model
                request(listen, "GET", "/console/", expect=404)
                request(listen, "GET", "/console/api/v1/models", expect=404)
            if "--config" in args:
                config.write_text(yaml)
            log = (root / f"{name}.log").read_text()
            assert all(key not in log for key in (env_key, "client-test-secret", "upstream-test-secret"))
            assert "Endpoint index:" not in log
        for provider, model, variable in [
            ("deepseek", "deepseek-flash", "DEEPSEEK_API_KEY"),
            ("openai", "text-embedding-3-small", "OPENAI_API_KEY"),
            ("anthropic", "claude-sonnet-4-6", "ANTHROPIC_API_KEY"),
            ("google", "gemini-2.5-flash", "GOOGLE_API_KEY"),
            ("openrouter", "openrouter/free", "OPENROUTER_API_KEY"),
        ]:
            listen = port()
            with process(root, provider, "--model", f"{provider}/{model}", "--listen", f"127.0.0.1:{listen}",
                         env={**background_env, variable: "catalog-test-key"}) as child:
                wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
                if provider == "openrouter":
                    assert request(listen, "GET", "/")["endpoints"] == {
                        "models": "/v1/models", "chat": CHAT, "embedding": EMBEDDING,
                    }
                models = request(listen, "GET", "/v1/models", key=env_key)
                assert [(m["id"], m["owned_by"]) for m in models["data"]] == [(model, "OpenLynx")]
        yaml_args = ["--config", str(config)]
        model_args = ["--model", "my-model", "--api-base", endpoint]
        if os.name == "posix":
            first = check_terminal_key(root, model_args, env, "stderr", env_key)
            second = check_terminal_key(root, model_args, env, "stdout", first)
            check_terminal_key(root, yaml_args, env, "stderr", second)
            check_terminal_key(root, yaml_args, background_env, "stderr", first, fixed_key=env_key)
            mixed = root / "vectors-and-tools.yaml"
            mixed.write_text(f"""models:
  - {{ id: vector-a, api_base: http://127.0.0.1:{upstream.server_port}/v1/embeddings, api_key: env.OPENLYNX_SMOKE_UPSTREAM_KEY }}
  - {{ id: vector-b, api_base: http://127.0.0.1:{upstream.server_port}/v1/embeddings, api_key: env.OPENLYNX_SMOKE_UPSTREAM_KEY }}
mcps:
  - {{ id: docs, url: http://127.0.0.1:{upstream.server_port}/tools, allowed_tools: [read] }}
keys: [{{ id: local, key: env.OPENLYNX_SMOKE_CLIENT_KEY }}]
""")
            check_terminal_key(root, ["--config", str(mixed)], {**env, "OPENLYNX_PUBLIC_ORIGIN": "https://gw.test:8443"},
                               "stderr", first, fixed_key="client-test-secret", services=["docs"], endpoints={
                                   "models": "/v1/models", "embedding": EMBEDDING,
                                   "mcp": "/mcp/{id}",
                               })
        data_dir = profile / ".openlynx"
        assert not data_dir.exists()
        data_dir.mkdir(mode=0o700)
        legacy = data_dir / "client.key"
        legacy.write_text("legacy-test-key\n")
        legacy.chmod(0o600)
        for args in (yaml_args, model_args):
            check_headless_keys(profile, args, env)
        assert list(data_dir.iterdir()) == [legacy] and legacy.read_text() == "legacy-test-key\n"
    print("OpenLynx YAML and quick model gateway smoke passed")


if __name__ == "__main__":
    main()
