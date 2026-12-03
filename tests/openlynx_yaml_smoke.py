"""Exercise YAML and quick model startup through the real CLI with one local upstream."""
import os
from pathlib import Path
import tempfile
import threading
from http.server import ThreadingHTTPServer

from rust_resource_smoke import Upstream, port, process, request, wait_for


def main():
    with tempfile.TemporaryDirectory() as directory, ThreadingHTTPServer(("127.0.0.1", 0), Upstream) as upstream:
        threading.Thread(target=upstream.serve_forever, daemon=True).start()
        root = Path(directory)
        config = root / "gateway.yaml"
        profile = root / "profile"
        profile.mkdir()
        key_file = profile / ".openlynx" / "client.key"
        endpoint = f"http://127.0.0.1:{upstream.server_port}/v1/chat/completions"
        env = {k: v for k, v in os.environ.items() if not k.startswith("NYRO_")}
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
            listen = f"127.0.0.1:{port()}"
            base = f"http://{listen}"
            body = {"model": model, "messages": [{"role": "user", "content": "Hello"}]}
            with process(root, name, *args, "--listen", listen, env=env):
                wait_for(lambda: request(base, "/readyz")[0] == 200)
                if configured_key:
                    assert not key_file.exists()
                    client = configured_key
                else:
                    client = key_file.read_text().strip()
                    assert client and (default_key is None or client == default_key)
                    default_key = client
                for key in (None, "wrong-key", "upstream-test-secret"):
                    assert request(base, "/v1/models", token=key)[0] == 401
                    assert request(base, "/v1/chat/completions", "POST", body, key)[0] == 401
                status, models = request(base, "/v1/models", token=client)
                assert status == 200 and [m["id"] for m in models["data"]] == [model]
                if "--config" in args:
                    config.write_text("invalid YAML after startup: [")
                status, response = request(base, "/v1/chat/completions", "POST", body, client)
                assert status == 200 and response["model"] == model
                assert request(base, "/console/")[0] == 404
                assert request(base, "/console/api/v1/models")[0] == 404
        for provider, model, variable in [
            ("deepseek", "deepseek-flash", "DEEPSEEK_API_KEY"),
            ("openai", "text-embedding-3-small", "OPENAI_API_KEY"),
            ("anthropic", "claude-sonnet-4-6", "ANTHROPIC_API_KEY"),
            ("google", "gemini-2.5-flash", "GOOGLE_API_KEY"),
            ("openrouter", "openrouter/free", "OPENROUTER_API_KEY"),
        ]:
            listen = f"127.0.0.1:{port()}"
            base = f"http://{listen}"
            with process(root, provider, "--model", f"{provider}/{model}", "--listen", listen,
                         env={**env, variable: "catalog-test-key"}):
                wait_for(lambda: request(base, "/readyz")[0] == 200)
                status, models = request(base, "/v1/models", token=default_key)
                assert status == 200 and [m["id"] for m in models["data"]] == [model]
        assert not (profile / ".openlynx" / "openlynx.db").exists()
        upstream.shutdown()
    print("OpenLynx YAML and quick model gateway smoke passed")


if __name__ == "__main__":
    main()
