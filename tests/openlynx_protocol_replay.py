"""Replay recorded vendor exchanges and all four wire formats against a personal YAML gateway."""
import base64
import copy
from http.server import BaseHTTPRequestHandler
import json
from pathlib import Path
import sys
import tempfile

from openlynx_smoke import BINARY, local_upstream, port, process, request_http, wait

FIXTURES = Path(__file__).resolve().parent / "fixtures"
CLIENT_KEY = "replay-client-key"
UPSTREAM_KEY = "replay-upstream-key"
ENDPOINTS = {
    "openai-chat": "/v1/chat/completions", "openai-responses": "/v1/responses",
    "anthropic-messages": "/v1/messages", "google-content": "/v1beta/models/fixture:generateContent",
}


def frames(body):
    """Decode SSE while preserving event names, frame order, multiline data and [DONE]."""
    events = []
    for frame in body.decode().replace("\r\n", "\n").split("\n\n"):
        lines = frame.splitlines()
        data = "\n".join(line[5:].removeprefix(" ") for line in lines if line.startswith("data:"))
        if data:
            name = next((line[6:].strip() for line in lines if line.startswith("event:")), "message")
            events.append((name, data if data == "[DONE]" else json.loads(data)))
    return events


def endpoint(protocol, model, stream):
    if protocol == "google-content":
        action = "streamGenerateContent?alt=sse" if stream else "generateContent"
        return f"/v1beta/models/{model}:{action}"
    return ENDPOINTS[protocol]


class ReplayUpstream(BaseHTTPRequestHandler):
    def log_message(self, *_):
        pass

    def do_POST(self):
        model = self.path.split("/")[1]
        path, mime, body = self.server.fixtures[model]
        assert self.path == f"/{model}{path}", self.path
        if ":generateContent" in path or ":streamGenerateContent" in path:
            assert self.headers["x-goog-api-key"] == UPSTREAM_KEY
        elif path.endswith("/messages"):
            assert self.headers["x-api-key"] == UPSTREAM_KEY
        else:
            assert self.headers["Authorization"] == f"Bearer {UPSTREAM_KEY}"
        self.server.calls.append((model, json.loads(self.rfile.read(int(self.headers["Content-Length"])))))
        self.send_response(200)
        self.send_header("Content-Type", mime)
        self.end_headers()
        self.wfile.write(body)


def call(listen, source, alias, payload, stream):
    headers = {"Content-Type": "application/json"}
    if source == "anthropic-messages":
        headers.update({"x-api-key": CLIENT_KEY, "anthropic-version": "2023-06-01"})
    elif source == "google-content":
        headers["x-goog-api-key"] = CLIENT_KEY
    else:
        headers["Authorization"] = f"Bearer {CLIENT_KEY}"
    status, mime, body = request_http(listen, "POST", endpoint(source, alias, stream), payload, headers)
    assert status == 200, (source, alias, status, body[:500])
    assert ("text/event-stream" if stream else "application/json") in mime, (source, alias, mime)
    return frames(body) if stream else json.loads(body)


def native_replay(listen, upstream, record):
    alias, wire = record["replay_model"], record["protocol"]
    _, mime, body = upstream.fixtures[alias]
    stream = "text/event-stream" in mime
    payload = copy.deepcopy(record["request"]["body_json"])
    if wire != "google-content":
        payload["model"] = alias
    if wire == "openai-chat" and stream:
        payload.setdefault("stream_options", {})["include_usage"] = True
    before = len(upstream.calls)
    actual = call(listen, wire, alias, payload, stream)
    expected_request = {**payload, "store": False} if wire == "openai-responses" else payload
    assert upstream.calls[before:] == [(alias, expected_request)], f"outbound request mismatch: {alias}"
    expected = frames(body) if stream else json.loads(body)
    for value in ([v for _, v in expected] if stream else [expected]):
        if not isinstance(value, dict):
            continue
        if wire == "anthropic-messages" and stream:
            value = value.get("message", {})
        elif wire == "openai-responses" and stream:
            value = value.get("response", {})
        if "model" in value:
            value["model"] = alias
    assert actual == expected, f"native response mismatch: {alias}"


def cross_request(wire, model, stream):
    if wire == "google-content":
        return {"contents": [{"role": "user", "parts": [{"text": "Hello"}]}],
                "generationConfig": {"maxOutputTokens": 32}}
    if wire == "openai-responses":
        return {"model": model, "input": "Hello", "max_output_tokens": 32, "stream": stream}
    return {"model": model, "messages": [{"role": "user", "content": "Hello"}],
            "max_tokens": 32, "stream": stream}


def check_conversion(wire, stream, result):
    if stream:
        events = [value for _, value in result]
        last = events[-1]
        if wire == "openai-chat":
            assert last == "[DONE]"
            text = "".join(choice["delta"].get("content") or "" for event in events[:-1] for choice in event["choices"])
        elif wire == "anthropic-messages":
            assert last["type"] == "message_stop"
            text = "".join(event["delta"]["text"] for event in events if event.get("delta", {}).get("type") == "text_delta")
        elif wire == "google-content":
            assert last["candidates"][0]["finishReason"] == "STOP"
            text = "".join(part["text"] for event in events for candidate in event.get("candidates", [])
                           for part in candidate.get("content", {}).get("parts", []))
        else:
            assert last["type"] == "response.completed"
            text = "".join(event["delta"] for event in events if event["type"] == "response.output_text.delta")
    elif wire == "openai-chat":
        text = result["choices"][0]["message"]["content"]
        if isinstance(text, list):
            text = "".join(part["text"] for part in text)
    elif wire == "anthropic-messages":
        text = result["content"][0]["text"]
    elif wire == "google-content":
        text = result["candidates"][0]["content"]["parts"][0]["text"]
    else:
        text = result["output"][0]["content"][0]["text"]
    assert text == "OpenLynx replay", text


def main():
    binary = Path(sys.argv[1]).resolve() if len(sys.argv) > 1 else BINARY
    fixtures, records = {}, {}
    for directory in ["protocol", "cassettes"]:
        for file in sorted((FIXTURES / directory).rglob("*.jsonl")):
            for line in file.read_text().splitlines():
                item = json.loads(line)
                alias, response = item["replay_model"], item["response"]
                assert alias not in records and response["status"] == 200, file
                records[alias] = item
                path = item["request"]["path"]
                if ":streamGenerateContent" in path:
                    path = path.split("?")[0] + "?alt=sse"
                fixtures[alias] = (path, response["headers"]["content-type"], base64.b64decode(response["body_base64"]))
    assert len(records) >= 37 and {r["protocol"] for r in records.values()} == ENDPOINTS.keys()
    for wire in ENDPOINTS:
        for stream in [False, True]:
            name = f"{wire}-{'stream' if stream else 'json'}"
            file = (FIXTURES / "protocol-matrix" / wire).with_suffix(".sse" if stream else ".json")
            fixtures[name] = (endpoint(wire, "fixture", stream), "text/event-stream" if stream else "application/json", file.read_bytes())

    with tempfile.TemporaryDirectory(prefix="openlynx-replay-") as directory, local_upstream(ReplayUpstream) as upstream:
        root, listen = Path(directory), port()
        upstream.fixtures, upstream.calls = fixtures, []
        models = []
        for name, (path, _, _) in fixtures.items():
            path = path.replace(":streamGenerateContent?alt=sse", ":generateContent")
            models.append({"id": name, "api_base": f"http://127.0.0.1:{upstream.server_port}/{name}{path}", "api_key": UPSTREAM_KEY})
        config = root / "gateway.yaml"
        config.write_text(json.dumps({"models": models, "keys": [{"id": "replay", "key": CLIENT_KEY}]}))
        with process(root, "replay", "--config", config, "--listen", f"127.0.0.1:{listen}", binary=binary) as child:
            wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
            for record in records.values():
                native_replay(listen, upstream, record)
            for target in ENDPOINTS:
                for stream in [False, True]:
                    model = f"{target}-{'stream' if stream else 'json'}"
                    for source in ENDPOINTS:
                        before = len(upstream.calls)
                        result = call(listen, source, model, cross_request(source, model, stream), stream)
                        [(name, forwarded)] = upstream.calls[before:]
                        assert name == model, (source, model)
                        if target == "google-content":
                            message = forwarded["contents"][0]["parts"]
                            limit = forwarded["generationConfig"]["maxOutputTokens"]
                        elif target == "openai-responses":
                            inputs = forwarded["input"]
                            message = inputs if isinstance(inputs, str) else inputs[0]["content"]
                            limit = forwarded["max_output_tokens"]
                        else:
                            message = forwarded["messages"][0]["content"]
                            limit = forwarded["max_tokens"]
                        text = message if isinstance(message, str) else "".join(part["text"] for part in message)
                        assert (text, limit) == ("Hello", 32), (source, model, forwarded)
                        check_conversion(source, stream, result)
    print(f"OpenLynx protocol replay passed: {len(records)} native recordings and 32 JSON/SSE protocol combinations")


if __name__ == "__main__":
    main()
