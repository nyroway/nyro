"""Exercise YAML and quick model startup through the real CLI with one local upstream."""
from http.server import BaseHTTPRequestHandler
import json
import os
from pathlib import Path
import re
import select
import subprocess
import tempfile

from openlynx_smoke import BINARY, gateway_environment, local_upstream, port, process, request, request_http, wait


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
        for secret in (b"invalid key marker", b"upstream-test-secret", b"olx_"):
            assert secret not in result.stdout + result.stderr


def read_terminal(fd):
    output = bytearray()
    while select.select([fd], [], [], 0)[0]:
        output.extend(os.read(fd, 4096))
    return bytes(output)


def check_terminal_key(root, args, env, stream, previous, fixed_key=None):
    master, slave = os.openpty()
    name = f"terminal-{stream}"
    listen = port()
    try:
        with process(root, name, *args, "--listen", f"127.0.0.1:{listen}", env={**env, "RUST_LOG": "off"},
                     **{stream: slave}) as child:
            wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
            output = read_terminal(master)
            if fixed_key is None:
                match = re.fullmatch(rb"Temporary client key: (olx_[A-Za-z0-9]{43})\r?\n", output)
                assert match, "expected one temporary key on the terminal"
                key = match.group(1).decode()
            else:
                assert not output, "configured credentials must stay off the terminal"
                key = fixed_key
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
                models = request(listen, "GET", "/v1/models", key=env_key)
                assert [(m["id"], m["owned_by"]) for m in models["data"]] == [(model, "OpenLynx")]
        yaml_args = ["--config", str(config)]
        model_args = ["--model", "my-model", "--api-base", endpoint]
        if os.name == "posix":
            first = check_terminal_key(root, model_args, env, "stderr", env_key)
            second = check_terminal_key(root, model_args, env, "stdout", first)
            check_terminal_key(root, yaml_args, env, "stderr", second)
            check_terminal_key(root, yaml_args, background_env, "stderr", first, fixed_key=env_key)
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
