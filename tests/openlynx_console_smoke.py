"""Browser acceptance for the embedded console. See docs/standalone/rust-serve.md."""
from contextlib import ExitStack, closing
from http.server import ThreadingHTTPServer
from pathlib import Path
import re
import tempfile
import threading
import sqlite3
import time

from playwright.sync_api import expect, sync_playwright

from mcp_gateway_smoke import UPSTREAM, request_http, wait
from openlynx_sqlite_smoke import LocalUpstream, MODEL, PUBLIC_MODEL, VENDOR_KEY, mcp, request
from rust_resource_smoke import port, process


def console_page(browser):
    page = browser.new_page()
    # Keep fixture secrets in this browser page's clipboard, independent of the user's clipboard.
    page.add_init_script("""Object.defineProperty(navigator, 'clipboard', { value: {
      async write(items) {
        if (window.denyCopy) throw new Error('clipboard denied');
        const text = await (await items[0].getType('text/plain')).text();
        if (window.deferCopy) await new Promise((_, reject) => { window.rejectCopy = reject; });
        window.copiedText = text;
      },
      async writeText(text) {
        if (window.denyCopy) throw new Error('clipboard denied');
        window.copiedText = text;
      }
    }});""")
    return page


def copy_key(page, key_id):
    row = page.get_by_role("row").filter(has=page.get_by_role("button", name=key_id, exact=True))
    with page.expect_response(lambda response: response.url.endswith("/console/api/v1/key-secret")) as response:
        row.get_by_role("button", name=re.compile(r"^(Copy key|Copied)$")).click()
    assert response.value.header_value("cache-control") == "no-store"
    expect(row.get_by_role("button", name="Copied", exact=True)).to_be_visible()
    value = page.evaluate("window.copiedText")
    assert value and value not in page.locator("body").inner_text()
    return value


def manage_client_keys(page, listen):
    nav = page.get_by_role("navigation", name="Navigation")
    dialog = page.get_by_role("dialog")
    existing_id = "editor with spaces "
    request(listen, "POST", "/console/api/v1/keys", {"id": existing_id, "key": "fixture-preserve-id"}, expect=201)
    nav.get_by_role("link", name="Keys").click()
    page.get_by_role("button", name=existing_id.strip(), exact=True).click()
    dialog.get_by_role("button", name="Edit", exact=True).click()
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(dialog).to_have_count(0)
    assert {"id": existing_id} in request(listen, "GET", "/console/api/v1/keys")
    assert copy_key(page, existing_id.strip()) == "fixture-preserve-id"
    page.get_by_role("button", name="Create key").click()
    dialog.get_by_label("Key ID").fill("editor")
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(dialog).to_have_count(0)
    editor_key = copy_key(page, "editor")
    request(listen, "GET", "/v1/models", key=editor_key)
    page.get_by_role("button", name="editor", exact=True).click()
    dialog.get_by_role("button", name="Rotate key").click()
    dialog.get_by_role("button", name="Rotate key").click()
    expect(dialog).to_have_count(0)
    replacement = copy_key(page, "editor")
    assert replacement != editor_key
    request(listen, "GET", "/v1/models", key=editor_key, expect=401)
    request(listen, "GET", "/v1/models", key=replacement)
    page.get_by_role("button", name="editor", exact=True).click()
    dialog.get_by_role("button", name="Delete").click()
    dialog.get_by_role("button", name="Delete").click()
    expect(page.get_by_role("button", name="editor", exact=True)).to_have_count(0)
    request(listen, "GET", "/v1/models", key=replacement, expect=401)
    nav.get_by_role("link", name="Logs").click()


def configure_llm(page, listen, url):
    nav = page.get_by_role("navigation", name="Navigation")
    dialog = page.get_by_role("dialog")
    reads = []
    page.on("request", lambda req: reads.append(req.post_data_json) if req.url.endswith("/key-secret") else None)
    nav.get_by_role("link", name="Keys").click()
    page.reload()
    page.get_by_role("button", name="default", exact=True).click()
    expect(dialog.get_by_text("Hidden", exact=True)).to_be_visible()
    page.keyboard.press("Escape")
    assert not reads
    key = copy_key(page, "default")
    assert copy_key(page, "default") == key and reads == [{"id": "default"}] * 2
    secret_path = "**/console/api/v1/key-secret"
    page.route(secret_path, lambda route: route.fulfill(status=503, json={"error": {"message": "Key unavailable"}}))
    page.get_by_role("row").filter(has_text="default").get_by_role("button", name=re.compile("Cop")).click()
    expect(page.get_by_role("alert")).to_have_text("Key unavailable")
    page.unroute(secret_path)
    page.evaluate("window.denyCopy = true")
    page.get_by_role("button", name="Copy key", exact=True).click()
    expect(dialog.get_by_label("Client key", exact=True)).to_be_visible()
    assert dialog.get_by_label("Client key", exact=True).inner_text() == key
    dialog.get_by_role("button", name="Done").click()
    assert key not in page.locator("body").inner_text()
    page.evaluate("window.denyCopy = false")
    page.evaluate("window.deferCopy = true")
    page.get_by_role("button", name="Copy key", exact=True).click()
    page.wait_for_function("typeof window.rejectCopy === 'function'")
    page.get_by_role("button", name="Create key").click()
    dialog.get_by_label("Key ID").fill("draft")
    page.evaluate("""async () => {
      window.rejectCopy(new Error('clipboard denied'));
      await new Promise(resolve => requestAnimationFrame(() => requestAnimationFrame(resolve)));
      window.deferCopy = false;
    }""")
    expect(dialog.get_by_label("Key ID")).to_have_value("draft", timeout=2000)
    dialog.get_by_role("button", name="Cancel").click()
    nav.get_by_role("link", name="Models").click()
    page.get_by_role("link", name="Providers", exact=True).click()
    page.get_by_role("button", name="Add provider").click()
    dialog.get_by_role("combobox", name="Provider", exact=True).select_option("openrouter")
    dialog.get_by_label("Upstream API key").fill("fixture-provider-key")
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(page.get_by_role("button", name="OpenRouter", exact=True)).to_be_visible()
    nav.get_by_role("link", name="Models").click()
    page.get_by_role("button", name="Add model").click()
    dialog.get_by_label("Configuration ID").fill("openrouter/example/unlisted")
    expect(dialog.get_by_label("Full upstream endpoint")).to_have_count(0)
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(page.get_by_role("button", name="example/unlisted", exact=True)).to_be_visible()
    page.get_by_role("button", name="Add model").click()
    dialog.get_by_label("Configuration ID").fill(MODEL)
    dialog.get_by_label("Full upstream endpoint").fill(url + "/v1/chat/completions?fixture=secret")
    dialog.get_by_label("Upstream API key").fill(VENDOR_KEY)
    dialog.get_by_role("button", name="Save", exact=True).click()
    page.get_by_role("button", name=PUBLIC_MODEL, exact=True).click()
    dialog.get_by_role("button", name="Edit", exact=True).click()
    expect(dialog.get_by_label("Full upstream endpoint")).to_have_value(url + "/v1/chat/completions")
    expect(dialog.get_by_label("Upstream API key")).to_have_value("")
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(dialog).to_have_count(0)
    saved = next(row for row in request(listen, "GET", "/console/api/v1/models") if row["id"] == MODEL)
    assert saved["has_url_query"] and saved["has_api_key"]
    nav.get_by_role("link", name="Overview").click()
    return key


def configure_mcp(page, listen, key, url):
    nav = page.get_by_role("navigation", name="Navigation")
    dialog = page.get_by_role("dialog")
    nav.get_by_role("link", name="MCP", exact=True).click()
    page.get_by_role("button", name="Add server").click()
    dialog.get_by_label("Server ID").fill("files")
    dialog.get_by_label("Upstream URL").fill(url + "/tools")
    dialog.get_by_role("textbox", name="Tool name 1").fill("broken")
    dialog.get_by_role("button", name="Add tool").click()
    dialog.get_by_role("textbox", name="Tool name 2").fill("read")
    dialog.get_by_label("Upstream token").fill(UPSTREAM)
    dialog.get_by_role("button", name="Save", exact=True).click()
    page.get_by_role("button", name="files", exact=True).click()
    expect(dialog).to_contain_text("/mcp/files")
    dialog.get_by_role("button", name="Edit", exact=True).click()
    expect(dialog.get_by_label("Upstream token")).to_have_value("")
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(dialog).to_have_count(0)
    assert mcp(listen, key, "tools/call", "read")["result"]["structuredContent"] == [1, 2]
    mcp(listen, key, "tools/call", "stream", expect=403)
    nav.get_by_role("link", name="Overview").click()


def verify_destination_edits(page, listen, url):
    nav = page.get_by_role("navigation", name="Navigation")
    dialog = page.get_by_role("dialog")
    other = url.replace("127.0.0.1", "localhost")
    nav.get_by_role("link", name="Models").click()
    expect(page.get_by_role("heading", name="Models", exact=True)).to_be_visible()
    page.get_by_role("button", name=PUBLIC_MODEL, exact=True).click()
    dialog.get_by_role("button", name="Edit", exact=True).click()
    dialog.get_by_label("Full upstream endpoint").fill(other + "/v1/messages")
    model_requires_key = dialog.get_by_label("Upstream API key").evaluate("input => input.required")
    dialog.get_by_role("button", name="Cancel").click()
    page.get_by_role("link", name="Providers", exact=True).click()
    page.get_by_role("button", name="OpenRouter", exact=True).click()
    dialog.get_by_role("button", name="Edit", exact=True).click()
    dialog.get_by_role("combobox", name="Provider", exact=True).select_option("anthropic")
    provider_requires_key = dialog.get_by_label("Upstream API key").evaluate("input => input.required")
    dialog.get_by_role("button", name="Cancel").click()
    names = ["read,write", " exact\ntool "]
    request(listen, "POST", "/console/api/v1/mcps", {"id": "literal-tools", "url": url + "/tools",
            "api_key": UPSTREAM, "allowed_tools": names}, expect=201)
    nav.get_by_role("link", name="MCP", exact=True).click()
    page.get_by_role("button", name="literal-tools").click()
    dialog.get_by_role("button", name="Edit", exact=True).click()
    dialog.get_by_label("Upstream URL").fill(other + "/no-token")
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(dialog).to_have_count(0)
    changed = request(listen, "GET", "/console/api/v1/mcps/literal-tools")
    assert model_requires_key and provider_requires_key
    assert changed["has_api_key"] is False
    assert changed["allowed_tools"] == names
    nav.get_by_role("link", name="Logs").click()


def exercise(directory, upstream, browser):
    listen = port()
    origin = f"http://127.0.0.1:{listen}"
    with process(directory, "console", "--database", str(directory / "console.db"),
                 "--listen", f"127.0.0.1:{listen}") as child:
        wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
        page = console_page(browser)
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto(origin + "/console/")
        expect(page.get_by_role("heading", name="Connect to OpenLynx")).to_be_visible()
        expect(page.get_by_text("No requests yet")).to_be_visible()
        expect(page.locator(".stats div").filter(has_text="Reported tokens").locator("dd")).to_have_text("—")
        expect(page.get_by_text(origin + "/v1", exact=True)).to_be_visible()
        url = f"http://127.0.0.1:{upstream.server_port}"
        key = configure_llm(page, listen, url)
        configure_mcp(page, listen, key, url)
        request(listen, "POST", "/v1/chat/completions", {"model": PUBLIC_MODEL,
                "messages": [{"role": "user", "content": "private-usage-fixture"}]}, key=key)
        mcp(listen, key, "tools/call", "broken")
        page.get_by_role("button", name="Refresh", exact=True).click()
        expect(page.get_by_role("button", name=PUBLIC_MODEL, exact=True)).to_be_visible()
        page.get_by_role("button", name="MCP Gateway", exact=True).click()
        expect(page.get_by_text(origin + "/mcp/files", exact=True)).to_be_visible()
        page.get_by_role("button", name=PUBLIC_MODEL, exact=True).click()
        detail = page.get_by_role("dialog")
        expect(detail).to_contain_text(PUBLIC_MODEL)
        expect(detail.get_by_text("6", exact=True)).to_be_visible()
        page.keyboard.press("Escape")
        page.get_by_role("link", name="View logs").click()
        page.get_by_role("navigation", name="Type").get_by_role("link", name="MCP", exact=True).click()
        expect(page).to_have_url(origin + "/console/logs?kind=mcp")
        page.reload()
        expect(page.get_by_role("columnheader", name="Method", exact=True)).to_be_visible()
        expect(page.get_by_text(PUBLIC_MODEL, exact=True)).to_have_count(0)
        page.get_by_role("row").filter(has_text="broken").get_by_role("button", name="files", exact=True).click()
        expect(detail).to_contain_text("Tool error")
        expect(detail.get_by_text("200", exact=True)).to_be_visible()
        expect(detail.get_by_text("broken", exact=True)).to_be_visible()
        page.keyboard.press("Escape")
        # Cross the real cursor boundary. The oldest model request must still be reachable.
        for i in range(51):
            message = "zero-usage-fixture" if i == 50 else "usage-omitted"
            request(listen, "POST", "/v1/chat/completions", {"model": PUBLIC_MODEL,
                    "messages": [{"role": "user", "content": message}]}, key=key)
        page.get_by_role("link", name="LLM", exact=True).click()
        rows = page.locator("tbody tr")
        expect(rows).to_have_count(50)
        rows.first.get_by_role("button").click()
        expect(detail.locator("dl div").filter(has_text="Total tokens").locator("dd")).to_have_text("0")
        page.keyboard.press("Escape")
        rows.nth(1).get_by_role("button").click()
        expect(detail.locator("dl div").filter(has_text="Total tokens").locator("dd")).to_have_text("—")
        page.keyboard.press("Escape")
        page.get_by_role("button", name="Load older requests").click()
        expect(rows).to_have_count(52)
        rows.last.get_by_role("button").click()
        expect(detail.locator("dl div").filter(has_text="Total tokens").locator("dd")).to_have_text("6")
        page.keyboard.press("Escape")
        failed_read = "**/console/api/v1/logs?*"
        page.route(failed_read, lambda route: route.fulfill(status=503, json={"error": {"message": "History unavailable"}}))
        page.get_by_role("button", name="Refresh", exact=True).click()
        expect(page.get_by_role("alert")).to_contain_text("History unavailable")
        page.unroute(failed_read)
        page.get_by_role("button", name="Retry", exact=True).click()
        expect(rows.first).to_be_visible()
        manage_client_keys(page, listen)
        verify_destination_edits(page, listen, url)
        page.get_by_role("button", name="中文", exact=True).click()
        page.set_viewport_size({"width": 390, "height": 844})
        expect(page.get_by_role("heading", name="请求日志")).to_be_visible()
        page.get_by_role("button", name="导航").click()
        expect(page.get_by_role("link", name="日志", exact=True)).to_be_focused()
        page.keyboard.press("Escape")
        expect(page.get_by_role("button", name="导航")).to_be_focused()
        page.get_by_role("button", name="导航").click()
        page.get_by_role("link", name="概览", exact=True).click()
        expect(page.get_by_role("heading", name="连接到 OpenLynx")).to_be_visible()
        assert page.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
        page.get_by_role("button", name="导航").click()
        page.get_by_role("link", name="密钥", exact=True).click()
        default_row = page.get_by_role("row").filter(has=page.get_by_role("button", name="default", exact=True))
        default_row.get_by_role("button", name="复制密钥").click()
        expect(default_row.get_by_role("button", name="已复制")).to_be_visible()
        assert page.evaluate("window.copiedText") == key
        assert not errors, errors
        page.close()
        return key


def verify_retention(directory, browser, default_key):
    # Only this test owns the stopped gateway's database. Give one request a known age.
    database = directory / "console.db"
    with closing(sqlite3.connect(database)) as db, db:
        db.execute("INSERT INTO logs(kind, timestamp_ms, duration_ms, status, outcome, model) "
                   "VALUES ('llm', ?, 1, 200, 'complete', 'aged-ui-request')",
                   (int((time.time() - 2 * 86400) * 1000),))
    listen = port()
    origin = f"http://127.0.0.1:{listen}"
    with process(directory, "retention", "--database", str(database), "--listen", f"127.0.0.1:{listen}") as child:
        wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
        page = console_page(browser)
        page.goto(origin + "/console/keys")
        assert copy_key(page, "default") == default_key
        page.get_by_role("link", name="Logs", exact=True).click()
        expect(page.get_by_role("button", name="aged-ui-request")).to_be_visible()
        before = request(listen, "GET", "/console/api/v1/logs/summary")["requests"]
        page.get_by_role("link", name="Settings", exact=True).click()
        page.reload()
        days = page.get_by_label("Retention (days)")
        expect(days).to_have_value("7")
        days.fill("1")
        page.get_by_role("button", name="Save changes").click()
        expect(page.get_by_role("status")).to_have_text("Changes saved")
        page.get_by_role("link", name="Overview", exact=True).click()
        expect(page.get_by_text("Last 1 day", exact=True)).to_be_visible()
        expect(page.locator(".stats div").filter(has=page.get_by_text("Requests", exact=True)).locator("dd")).to_have_text(str(before - 1))
        page.get_by_role("link", name="View logs").click()
        expect(page.locator("tbody tr").first).to_be_visible()
        expect(page.get_by_role("button", name="aged-ui-request")).to_have_count(0)
        page.close()


def main():
    with ExitStack() as stack:
        directory = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="openlynx-console-")))
        upstream = stack.enter_context(ThreadingHTTPServer(("127.0.0.1", 0), LocalUpstream))
        threading.Thread(target=upstream.serve_forever, daemon=True).start()
        stack.callback(upstream.shutdown)
        playwright = stack.enter_context(sync_playwright())
        browser = playwright.chromium.launch()
        stack.callback(browser.close)
        default_key = exercise(directory, upstream, browser)
        verify_retention(directory, browser, default_key)
    print("OpenLynx browser console smoke passed")


if __name__ == "__main__":
    main()
