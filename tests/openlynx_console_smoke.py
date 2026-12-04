"""Browser acceptance for the embedded console. See docs/standalone/rust-serve.md."""
from contextlib import ExitStack
from http.server import ThreadingHTTPServer
from pathlib import Path
import tempfile
import threading

from playwright.sync_api import expect, sync_playwright

from mcp_gateway_smoke import UPSTREAM, request_http, wait
from openlynx_sqlite_smoke import LocalUpstream, MODEL, PUBLIC_MODEL, VENDOR_KEY, mcp, request
from rust_resource_smoke import port, process


def exercise(directory, upstream, browser):
    listen = port()
    origin = f"http://127.0.0.1:{listen}"
    api = "/console/api/v1/"
    with process(directory, "console", "--database", str(directory / "console.db"),
                 "--listen", f"127.0.0.1:{listen}") as child:
        wait(lambda: request_http(listen, "GET", "/readyz")[0] == 200, child)
        page = browser.new_page()
        errors = []
        page.on("pageerror", lambda error: errors.append(str(error)))
        page.goto(origin + "/console/")
        expect(page.get_by_role("heading", name="Connect to OpenLynx")).to_be_visible()
        expect(page.get_by_text("No requests yet")).to_be_visible()
        expect(page.locator(".stats div").filter(has_text="Reported tokens").locator("dd")).to_have_text("—")
        expect(page.get_by_text(origin + "/v1", exact=True)).to_be_visible()
        # Visiting the page must leave the one-time plaintext available to its owner.
        key = request(listen, "POST", api + "bootstrap-key")["key"]
        url = f"http://127.0.0.1:{upstream.server_port}"
        request(listen, "POST", api + "models", {"id": MODEL, "api_base": url + "/v1/chat/completions",
                "api_key": VENDOR_KEY}, expect=201)
        request(listen, "POST", api + "mcps", {"id": "files", "url": url + "/tools",
                "api_key": UPSTREAM, "allowed_tools": ["broken"]}, expect=201)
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
        page.get_by_role("link", name="MCP", exact=True).click()
        expect(page).to_have_url(origin + "/console/logs?kind=mcp")
        page.reload()
        expect(page.get_by_role("columnheader", name="Method", exact=True)).to_be_visible()
        expect(page.get_by_text(PUBLIC_MODEL, exact=True)).to_have_count(0)
        page.get_by_role("button", name="files", exact=True).click()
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
        assert not errors, errors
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
        exercise(directory, upstream, browser)
    print("OpenLynx browser console smoke passed")


if __name__ == "__main__":
    main()
