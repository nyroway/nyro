"""Browser acceptance for the embedded OpenLynx console."""
from contextlib import ExitStack, closing
from pathlib import Path
import re
import tempfile
import sqlite3
import time

from playwright.sync_api import expect, sync_playwright

from openlynx_smoke import (
    MODEL, PUBLIC_MODEL, UPSTREAM, VENDOR_KEY, LocalUpstream, local_upstream,
    mcp, port, process, request, request_http, wait,
)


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


def verify_catalog_refresh(page, listen):
    path = "**/console/api/v1/provider-catalog"
    refresh_path = path + "/refresh"
    previous = request(listen, "GET", "/console/api/v1/provider-catalog")
    models = [f"fixture/refreshed-{n:03d}" for n in range(372)]
    models[-1] += "-" + "extended-" * 16 + "model"
    updated = [{**provider, "models": models} if provider["id"] == "openrouter" else provider
               for provider in previous]
    reads, refreshes = [], []
    page.route(refresh_path, lambda route: refreshes.append(route))
    # Start with an empty browser query cache and an offline browser event; loopback still works.
    page.goto(f"http://127.0.0.1:{listen}/console/")
    nav = page.get_by_role("navigation", name="Navigation")
    expect(nav).to_be_visible()
    page.evaluate("window.dispatchEvent(new Event('offline'))")
    nav.get_by_role("link", name="Models").click()
    expect(page.get_by_role("button", name="example/unlisted", exact=True)).to_be_visible()
    page.get_by_role("link", name="Providers", exact=True).click()
    row = page.get_by_role("row").filter(has=page.get_by_role("button", name="OpenRouter", exact=True))
    expect(row).to_contain_text(next(p["models"][0] for p in previous if p["id"] == "openrouter"))
    # Hold a local read that began before the manual refresh.
    page.route(path, lambda route: reads.append(route))
    with page.expect_request(path):
        page.get_by_role("button", name="Refresh", exact=True).click()
    assert not refreshes
    refresh = page.get_by_role("button", name="Refresh catalog", exact=True)
    expect(refresh).to_be_enabled()
    with page.expect_request(refresh_path) as sent:
        refresh.press("Enter")
    assert sent.value.method == "POST" and sent.value.post_data is None
    expect(page.get_by_role("button", name="Refreshing catalog…")).to_be_disabled()
    refreshes.pop().fulfill(json=updated)
    expect(page.get_by_role("status")).to_have_text("Catalog refreshed")
    reads.pop().fulfill(json=previous)
    expect(page.get_by_role("button", name="Refresh", exact=True)).to_be_enabled()
    expect(row).to_contain_text(models[0])
    expect(row).to_contain_text("370 more")
    expect(row).not_to_contain_text(models[-1])
    search = page.get_by_role("searchbox", name="Search this list")
    search.fill(models[-1])
    row.get_by_role("button", name="OpenRouter").click()
    dialog = page.get_by_role("dialog")
    suggestions = dialog.get_by_role("list", name="Suggested models").get_by_role("listitem")
    expect(suggestions).to_have_count(372)
    page.set_viewport_size({"width": 390, "height": 844})
    suggestions.last.scroll_into_view_if_needed()
    expect(suggestions.last).to_have_text(models[-1])
    expect(suggestions.last).to_be_in_viewport()
    assert dialog.evaluate("el => el.scrollWidth <= el.clientWidth")
    page.keyboard.press("Escape")
    page.set_viewport_size({"width": 1280, "height": 720})
    search.fill("")

    page.get_by_role("button", name="中文", exact=True).click()
    expect(page.get_by_role("status")).to_have_text("目录已刷新")
    expect(row).to_contain_text("另有 370 个")
    with page.expect_request(refresh_path):
        page.get_by_role("button", name="刷新目录", exact=True).click()
    expect(page.get_by_role("button", name="正在刷新目录…")).to_be_disabled()
    refreshes.pop().fulfill(status=502, json={"error": {"code": "catalog_refresh_failed"}})
    expect(page.get_by_role("alert")).to_contain_text("刷新目录失败")
    expect(row).to_contain_text(models[0])
    page.get_by_role("button", name="EN", exact=True).click()
    expect(page.get_by_role("alert")).to_contain_text("Could not refresh the catalog")

    # The form must see the successful response even while its next local read is outstanding.
    nav.get_by_role("link", name="Models").click()
    expect(page.get_by_role("button", name="example/unlisted", exact=True)).to_be_visible()
    page.get_by_role("button", name="Add model").click()
    model = dialog.get_by_label("Configuration ID")
    model.fill("openrouter/")
    options = dialog.locator("datalist option")
    expect(options).to_have_count(372)
    expect(options.last).to_have_attribute("value", "openrouter/" + models[-1])
    page.unroute(path)
    for read in reads:
        read.fulfill(json=updated)
    page.unroute(refresh_path)
    model.fill("openrouter/fixture/hand-entered")
    dialog.get_by_role("button", name="Save", exact=True).click()
    expect(page.get_by_role("button", name="fixture/hand-entered", exact=True)).to_be_visible()
    page.evaluate("window.dispatchEvent(new Event('online'))")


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
        verify_catalog_refresh(page, listen)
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


def submit_login(page, password):
    field = page.get_by_label("Console password", exact=True)
    expect(field).to_have_attribute("type", "password")
    field.fill(password)
    page.get_by_role("button", name="Sign in", exact=True).click()


def verify_console_login(directory, browser):
    listen = port()
    origin = f"http://127.0.0.1:{listen}"
    first, second = " first console fixture ", "replacement console fixture"
    with process(directory, "login", "--database", str(directory / "login.db"),
                 "--listen", f"127.0.0.1:{listen}") as child, browser.new_context() as profile:
        wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
        settings = console_page(profile)
        settings.goto(origin + "/console/settings")
        expect(settings.get_by_role("heading", name="Console password")).to_be_visible()
        expect(settings.get_by_label("Current password")).to_have_count(0)
        expect(settings.get_by_role("button", name="Sign out")).to_have_count(0)
        settings.get_by_label("New password", exact=True).fill(first)
        settings.get_by_label("Confirm new password").fill("mismatch")
        settings.get_by_role("button", name="Set password").click()
        expect(settings.get_by_role("alert")).to_contain_text("match")

        keys = console_page(profile)
        deep_link = origin + "/console/keys?from=bookmark"
        keys.goto(deep_link)
        keys.evaluate("window.denyCopy = true")
        keys.get_by_role("button", name="Copy key", exact=True).click()
        secret = keys.get_by_role("dialog").get_by_label("Client key", exact=True)
        expect(secret).to_be_visible()
        fixture_key = secret.inner_text()
        settings.get_by_label("Confirm new password").fill(first)
        settings.get_by_role("button", name="Set password").click()
        for tab in [settings, keys]:
            expect(tab.get_by_role("heading", name="Sign in to OpenLynx")).to_be_visible()
            expect(tab.get_by_role("navigation")).to_have_count(0)
        assert fixture_key not in keys.locator("body").inner_text()

        reads = []
        keys.on("request", lambda req: reads.append(req.url.split("/api/v1/")[1])
                if "/console/api/v1/" in req.url else None)
        keys.set_viewport_size({"width": 390, "height": 844})
        session_path = "**/console/api/v1/session"
        keys.route(session_path, lambda route: route.fulfill(status=503, json={"error": {"code": "unavailable"}}))
        keys.reload()
        expect(keys.get_by_role("alert")).to_contain_text("Could not check console access")
        keys.unroute(session_path)
        keys.get_by_role("button", name="Retry").click()
        keys.get_by_role("button", name="中文").click()
        expect(keys.get_by_label("控制台密码")).to_be_visible()
        assert keys.evaluate("document.documentElement.scrollWidth <= window.innerWidth")
        keys.get_by_role("button", name="EN", exact=True).click()
        submit_login(keys, first.strip())
        expect(keys.get_by_role("alert")).to_be_visible()
        assert reads and set(reads) == {"session"}, reads
        submit_login(keys, first)
        expect(keys.get_by_role("button", name="default", exact=True)).to_be_visible()
        expect(keys).to_have_url(deep_link)
        assert fixture_key not in keys.locator("body").inner_text()

        settings.reload()
        current = settings.get_by_label("Current password")
        current.fill("incorrect")
        settings.get_by_label("New password", exact=True).fill(second)
        settings.get_by_label("Confirm new password").fill(second)
        settings.get_by_role("button", name="Change password").click()
        expect(settings.get_by_role("alert")).to_contain_text("current password")
        current.fill(first)
        settings.get_by_role("button", name="Change password").click()
        for tab in [settings, keys]:
            expect(tab.get_by_label("Console password", exact=True)).to_be_visible()
        submit_login(settings, first)
        expect(settings.get_by_role("alert")).to_be_visible()
        submit_login(settings, second)
        expect(current).to_have_value("")

        # Revoke the server session without sending the UI's cross-tab notification.
        assert settings.evaluate("""async () =>
            (await fetch('/console/api/v1/session', {method: 'DELETE'})).status""") == 204
        settings.get_by_role("button", name="Refresh", exact=True).click()
        expect(settings.get_by_label("Console password", exact=True)).to_be_visible()
        expect(current).to_have_count(0)
        expect(keys.get_by_label("Console password", exact=True)).to_be_visible()
        pending = []
        keys.route("**/console/api/v1/keys", lambda route: pending.append(route))
        with keys.expect_request(lambda req: req.url.endswith("/console/api/v1/keys")):
            submit_login(settings, second)
        # A new session must wait for its own response before showing cached key metadata.
        expect(keys.get_by_role("status")).to_have_text("Loading…")
        expect(keys.get_by_role("button", name="default", exact=True)).to_have_count(0)
        pending[0].continue_()
        expect(keys.get_by_role("button", name="default", exact=True)).to_be_visible()
        settings.get_by_role("button", name="Sign out").click()
        for tab in [settings, keys]:
            expect(tab.get_by_label("Console password", exact=True)).to_be_visible()
            assert tab.evaluate("([a, b]) => Object.values(localStorage).every(v => !v.includes(a) && !v.includes(b))",
                                [first, second])

        keys.unroute("**/console/api/v1/keys")
        submit_login(settings, second)
        remove = settings.get_by_role("button", name="Remove password", exact=True)
        remove.click()
        expect(current).to_be_focused()
        expect(settings.get_by_label("New password", exact=True)).to_have_count(0)
        settings.get_by_role("button", name="Cancel", exact=True).click()
        expect(settings.get_by_role("button", name="Change password")).to_be_visible()
        remove.click()
        current.fill("incorrect")
        remove.click()
        expect(settings.get_by_role("alert")).to_contain_text("current password")
        current.fill(second)
        remove.click()
        expect(settings.get_by_role("button", name="Set password")).to_be_visible()
        expect(settings).to_have_url(origin + "/console/settings")
        assert not any(cookie["name"] == f"openlynx_console_{listen}" for cookie in profile.cookies())
        expect(remove).to_have_count(0)
        expect(current).to_have_count(0)
        expect(keys.get_by_role("button", name="default", exact=True)).to_be_visible()
        expect(keys.get_by_role("button", name="Sign out")).to_have_count(0)


def main():
    with ExitStack() as stack:
        directory = Path(stack.enter_context(tempfile.TemporaryDirectory(prefix="openlynx-console-")))
        upstream = stack.enter_context(local_upstream(LocalUpstream))
        playwright = stack.enter_context(sync_playwright())
        browser = playwright.chromium.launch()
        stack.callback(browser.close)
        default_key = exercise(directory, upstream, browser)
        verify_retention(directory, browser, default_key)
        verify_console_login(directory, browser)
    print("OpenLynx browser console smoke passed")


if __name__ == "__main__":
    main()
