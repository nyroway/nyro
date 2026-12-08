"""Exercise MCP discovery, authorization, progress and LLM access on a personal gateway."""
import json
from pathlib import Path
import tempfile

from openlynx_smoke import (
    RESULT, REVISION, UPSTREAM, MCPUpstream, local_upstream, port, process, request, request_http, wait,
)

CLIENT = "mcp-client-sensitive-marker"


def rpc_messages(mime, body):
    if "text/event-stream" in mime:
        return [json.loads(line[6:]) for line in body.splitlines() if line.startswith(b"data: ")]
    return [json.loads(body)]


def mcp(listen, method="tools/call", name="read", server="one", key=CLIENT, cursor=None, progress_token="smoke-progress"):
    meta = {"io.modelcontextprotocol/protocolVersion": REVISION,
            "io.modelcontextprotocol/clientInfo": {"name": "openlynx-smoke", "version": "1"},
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
    return request_http(listen, "POST", f"/mcp/{server}", {"jsonrpc": "2.0", "id": 7, "method": method, "params": params}, headers)

def main():
    with tempfile.TemporaryDirectory(prefix="openlynx-mcp-") as directory, local_upstream(MCPUpstream) as upstream:
        root = Path(directory)
        listen = port()
        config = root / "personal.yaml"
        upstream_base = f"http://127.0.0.1:{upstream.server_port}"
        args = ["--config", str(config), "--listen", f"127.0.0.1:{listen}"]
        env_key = "mcp-environment-client-marker"
        environment = {"TEST_MCP_TOKEN": UPSTREAM, "OPENLYNX_CLIENT_KEY": env_key, "RUST_LOG": "debug,rmcp=trace"}

        mcps_yaml = f"""mcps:
  - id: one
    url: {upstream_base}/one
    api_key: env.TEST_MCP_TOKEN
    allowed_tools: [read]
  - id: two
    url: {upstream_base}/no-token
    allowed_tools: [read, stream]
"""
        config.write_text(mcps_yaml)
        with process(root, "environment-key", *args, env=environment) as child:
            wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
            assert request(listen, "GET", "/")["endpoints"] == {"mcp": "/mcp/{id}"}
            assert mcp(listen, key=env_key)[0] == 200
            assert mcp(listen, key=None)[0] == 401
            assert request(listen, "GET", "/v1/models", key=env_key)["data"] == []

        config.write_text(mcps_yaml + f"""models:
  - id: public
    api_base: {upstream_base}/v1/chat/completions
    api_key: llm-upstream-test-key
keys:
  - id: client
    key: {CLIENT}
""")
        with process(root, "explicit-key", *args, env=environment) as child:
            wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
            prompt = {"model": "public", "messages": [{"role": "user", "content": "hello"}]}
            chat = request(listen, "POST", "/v1/chat/completions", prompt, key=CLIENT)
            assert chat["choices"][0]["message"]["content"] == "hello"
            for invalid in [env_key, UPSTREAM]:
                request(listen, "POST", "/v1/chat/completions", prompt, key=invalid, expect=401)
                assert mcp(listen, key=invalid)[0] == 401
            for server, allowed in [("one", ["read"]), ("two", ["read", "stream"])]:
                status, _, body = mcp(listen, method="tools/list", server=server, cursor="next-page")
                assert status == 200 and [t["name"] for t in json.loads(body)["result"]["tools"]] == allowed
                status, _, body = mcp(listen, server=server)
                assert status == 200 and json.loads(body)["result"]["structuredContent"] == [1, 2]
            before = list(MCPUpstream.calls)
            assert mcp(listen, server="one", name="stream")[0] == 403
            assert mcp(listen, server="two", name="hidden")[0] == 403
            assert mcp(listen, server="missing")[0] == 404
            assert MCPUpstream.calls == before
            for method, token_value in [("tools/call", "client-call"), ("tools/list", 37), ("tools/call", None)]:
                status, mime, body = mcp(listen, method=method, name="stream", server="two", progress_token=token_value,
                                         cursor="progress-page" if method == "tools/list" else None)
                assert status == 200
                events = rpc_messages(mime, body)
                assert events[-1]["id"] == 7 and "result" in events[-1]
                assert all(e["method"] == "notifications/progress" for e in events[:-1])
                assert [(e["params"]["progressToken"], e["params"]["progress"]) for e in events[:-1]] == (
                    [] if token_value is None else [(token_value, 1), (token_value, 2)]
                ), events

        assert not (root / ".openlynx").exists()
        for log in root.glob("*.log"):
            output = log.read_text()
            for secret in [CLIENT, env_key, UPSTREAM, RESULT]:
                assert secret not in output, "sensitive data found in gateway logs"
    print("OpenLynx personal MCP smoke passed")


if __name__ == "__main__":
    main()
