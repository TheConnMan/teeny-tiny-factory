"""Drive the shipped UI against two web apps sharing real PostgreSQL."""
from contextlib import contextmanager
from threading import Thread

from playwright.sync_api import expect, sync_playwright
from werkzeug.serving import make_server

from factory.web import create_app
from test_engine import system


@contextmanager
def serve(node, pool, directory, providers=None):
    server = make_server("127.0.0.1", 0, None, threaded=True)
    origin = f"http://127.0.0.1:{server.server_port}"
    server.app = create_app(node, pool, dict(TF_ORIGINS=origin, TF_SECRETS_DIR=str(directory),
                                              TF_REPO=node.repo), providers)
    thread = Thread(target=server.serve_forever, daemon=True)
    thread.start()
    try:
        yield origin
    finally:
        server.shutdown()
        server.server_close()
        thread.join(2)


def login(browser, origin, name, width, errors):
    page = browser.new_page(viewport={"width": width, "height": 800}, color_scheme="dark")
    page.set_default_timeout(5000)
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.goto(origin)
    expect(page).to_have_url(origin + "/login")
    fits(page)
    page.locator('[name=username]').fill(name)
    page.locator('[name=password]').fill("sample")
    page.locator('form button').click()
    expect(page).to_have_url(origin + "/")
    expect(page.locator(".logout-form input")).not_to_have_value("")
    return page


def fits(page):
    assert page.evaluate("document.documentElement.scrollWidth <= innerWidth")


def test_shared_ticket_keyboard_theme_and_phone(system, tmp_path):
    (first, second), repo, _, pool = system
    (tmp_path / "admin-login").write_text("alex:sample")
    (tmp_path / "team-logins").write_text("reader:viewer:sample")
    first.import_existing = True
    first.sync()
    posted, errors = [], []
    repo.comment = lambda *args: posted.append(args) or {"id": 44}
    with serve(first, pool, tmp_path) as a, serve(second, pool, tmp_path) as b, sync_playwright() as pw:
        browser = pw.chromium.launch()
        try:
            desktop = login(browser, a, "alex", 1280, errors)
            desktop.locator("[data-theme-mode-toggle]").click()
            desktop.reload()
            expect(desktop.locator("html")).to_have_attribute("data-mode", "light")
            desktop.keyboard.press("Control+k")
            expect(desktop.get_by_role("combobox")).to_be_focused()
            desktop.keyboard.press("Escape")
            expect(desktop.locator("dialog")).to_be_hidden()
            desktop.keyboard.press("Control+k")
            desktop.get_by_role("combobox").fill("Change")
            desktop.keyboard.press("Enter")
            expect(desktop).to_have_url(a + "/t/7")
            phone = login(browser, b, "reader", 360, errors)
            fits(phone)
            phone.goto(b + "/t/7")
            expect(phone.locator("#view")).to_contain_text("A small change.")
            fits(phone)
            expect(phone.locator("textarea.composer-input")).to_have_count(0)
            message = "Please keep the regression test."
            desktop.locator("textarea.composer-input").fill(message)
            desktop.get_by_role("button", name="Send", exact=True).click()
            expect(phone.locator("#view")).to_contain_text(message, timeout=10000)
            assert len(posted) == 1 and posted[0][:2] == (7, "local:alex\n" + message)
            desktop.locator("[data-logout]").click()
            expect(desktop).to_have_url(a + "/login")
            assert desktop.request.get(a + "/api/state").status == 401
            assert not errors
        finally:
            browser.close()


def test_mobile_merge_rejects_new_head(system, tmp_path):
    (node, _), repo, _, pool = system
    (tmp_path / "admin-login").write_text("alex:sample")
    repo.branch = "teeny-tiny/7-1"
    repo.git("checkout", "-b", repo.branch)
    repo.created = True
    node.sync()
    errors = []
    with serve(node, pool, tmp_path) as origin, sync_playwright() as pw:
        browser = pw.chromium.launch()
        try:
            page = login(browser, origin, "alex", 390, errors)
            page.goto(origin + "/t/7")
            page.locator('[data-action="arm-merge"]').click()
            page.wait_for_timeout(450)  # Confirm ignores double clicks for 400 ms.
            repo.git("commit", "--allow-empty", "-m", "Unreviewed change")
            page.locator('[data-action="confirm-merge"]').click()
            expect(page.locator(".merge-error")).to_contain_text("The branch changed")
            fits(page)
            assert repo.merged == 0
            node.sync()
            page.reload()
            page.locator('[data-action="arm-merge"]').click()
            page.wait_for_timeout(450)  # Confirm ignores double clicks for 400 ms.
            with page.expect_response("**/api/merge?t=7") as response:
                page.locator('[data-action="confirm-merge"]').click()
            assert response.value.ok and repo.merged == 1
            expect(page.locator(".merge-btn")).to_have_count(0)
            assert not errors
        finally:
            browser.close()


def test_mobile_provider_setup(system, tmp_path, monkeypatch):
    from factory.main import provider_store
    from factory.linear import Linear

    (node, _), _, _, pool = system
    (tmp_path / "admin-login").write_text("alex:sample")
    providers = provider_store(pool, dict(TF_REPO=node.repo, TF_WORKER_SECRET="s"*32), lambda _: "")
    monkeypatch.setattr(Linear, "query", lambda *a, **k: dict(viewer=dict(id="one"),
        teams=dict(nodes=[dict(key="ENG", members=dict(nodes=[dict(id="one")]))])))
    errors = []
    with serve(node, pool, tmp_path, providers) as origin, sync_playwright() as pw:
        browser = pw.chromium.launch()
        page = login(browser, origin, "alex", 360, errors)
        page.goto(origin + "/admin")
        card = page.locator(".provider-card").filter(has_text="Tickets · Linear")
        card.get_by_text("Set up", exact=True).click()
        fits(page)
        card.get_by_label("Team key").fill("ENG")
        card.get_by_label("Linear member ID").fill("one")
        card.get_by_label("GitHub login").select_option("alex")
        card.get_by_label("API key", exact=True).fill("synthetic-key")
        card.get_by_text("Test connection").click()
        expect(card).to_contain_text("Nothing saved")
        assert not providers.status()["linear"]["configured"]
        card.get_by_text("Connect", exact=True).click()
        expect(card).to_contain_text("Configured")
        page.get_by_label("Ticket source").select_option("linear")
        page.locator(".providers").get_by_text("Apply", exact=True).click()
        expect(page.locator(".providers > .hint")).to_contain_text("settings saved")
        page.reload()
        expect(page.get_by_label("Ticket source")).to_have_value("linear")
        card.get_by_text("Configure", exact=True).click()
        expect(card.get_by_label("API key", exact=True)).to_have_value("")
        page.on("dialog", lambda dialog: dialog.accept())
        card.get_by_text("Disconnect", exact=True).click()
        expect(card).to_contain_text("Not set up")
        assert not errors
        browser.close()
