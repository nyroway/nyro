"""Exercise YAML and quick model startup through the real CLI with one local upstream."""
from http.server import BaseHTTPRequestHandler
import json
import os
from pathlib import Path
import tempfile

from openlynx_smoke import local_upstream, port, process, request, request_http, wait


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


def main():
    with tempfile.TemporaryDirectory() as directory, local_upstream(Upstream) as upstream:
        root = Path(directory)
        config = root / "gateway.yaml"
        profile = root / "profile"
        profile.mkdir()
        key_file = profile / ".openlynx" / "client.key"
        endpoint = f"http://127.0.0.1:{upstream.server_port}/v1/chat/completions"
        env = {k: v for k, v in os.environ.items() if not k.startswith("OPENLYNX_")}
        env.update(HOME=str(profile), USERPROFILE=str(profile), OPENLYNX_API_KEY="upstream-test-secret",
                   OPENLYNX_SMOKE_UPSTREAM_KEY="upstream-test-secret", OPENLYNX_SMOKE_CLIENT_KEY="client-test-secret")
        default_key = None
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
                config.write_text(yaml)
            listen = port()
            body = {"model": model, "messages": [{"role": "user", "content": "Hello"}]}
            with process(root, name, *args, "--listen", f"127.0.0.1:{listen}", env=env) as child:
                wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
                if configured_key:
                    assert not key_file.exists()
                    client = configured_key
                else:
                    client = key_file.read_text().strip()
                    assert client and (default_key is None or client == default_key)
                    default_key = client
                for key in (None, "wrong-key", "upstream-test-secret"):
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
        for provider, model, variable in [
            ("deepseek", "deepseek-flash", "DEEPSEEK_API_KEY"),
            ("openai", "text-embedding-3-small", "OPENAI_API_KEY"),
            ("anthropic", "claude-sonnet-4-6", "ANTHROPIC_API_KEY"),
            ("google", "gemini-2.5-flash", "GOOGLE_API_KEY"),
            ("openrouter", "openrouter/free", "OPENROUTER_API_KEY"),
        ]:
            listen = port()
            with process(root, provider, "--model", f"{provider}/{model}", "--listen", f"127.0.0.1:{listen}",
                         env={**env, variable: "catalog-test-key"}) as child:
                wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
                models = request(listen, "GET", "/v1/models", key=default_key)
                assert [(m["id"], m["owned_by"]) for m in models["data"]] == [(model, "OpenLynx")]
        assert not (profile / ".openlynx" / "openlynx.db").exists()
    print("OpenLynx YAML and quick model gateway smoke passed")


if __name__ == "__main__":
    main()
