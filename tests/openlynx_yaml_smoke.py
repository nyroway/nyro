"""Exercise the personal gateway through its real CLI with a local model endpoint."""
from pathlib import Path
import tempfile
import threading
from http.server import ThreadingHTTPServer
from unittest.mock import patch

from rust_resource_smoke import Upstream, port, process, request, wait_for


def main():
    with tempfile.TemporaryDirectory() as directory, ThreadingHTTPServer(("127.0.0.1", 0), Upstream) as upstream:
        threading.Thread(target=upstream.serve_forever, daemon=True).start()
        root = Path(directory)
        config = root / "gateway.yaml"
        config.write_text(f"""models:
  - id: openlynx/team/my-model
    api_base: http://127.0.0.1:{upstream.server_port}/v1/chat/completions
    api_key: env.OPENLYNX_SMOKE_UPSTREAM_KEY
keys:
  - id: local
    key: env.OPENLYNX_SMOKE_CLIENT_KEY
""")
        listen = f"127.0.0.1:{port()}"
        base = f"http://{listen}"
        client = "client-test-secret"
        body = {"model": "team/my-model", "messages": [{"role": "user", "content": "Hello"}]}
        with patch.dict("os.environ", OPENLYNX_SMOKE_UPSTREAM_KEY="upstream-test-secret", OPENLYNX_SMOKE_CLIENT_KEY=client):
            with process(root, "gateway", "serve", "--config", str(config), "--listen", listen):
                wait_for(lambda: request(base, "/readyz")[0] == 200)
                for key in (None, "wrong-key"):
                    assert request(base, "/v1/models", token=key)[0] == 401
                    assert request(base, "/v1/chat/completions", "POST", body, key)[0] == 401
                status, models = request(base, "/v1/models", token=client)
                assert status == 200 and [m["id"] for m in models["data"]] == ["team/my-model"]
                config.write_text("invalid YAML after startup: [")
                status, response = request(base, "/v1/chat/completions", "POST", body, client)
                assert status == 200 and response["model"] == "team/my-model"
                assert request(base, "/console/")[0] == 404
                assert request(base, "/console/api/v1/models")[0] == 404
        upstream.shutdown()
    print("OpenLynx YAML gateway smoke passed")


if __name__ == "__main__":
    main()
