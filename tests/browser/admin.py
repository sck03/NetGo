"""Run via TestAdminConsole against the embedded UI on a temporary loopback server."""

import re
import sys
from urllib.parse import urlsplit

from playwright.sync_api import expect, sync_playwright


def check_layout(page):
    expect(page.get_by_role('alert')).to_have_count(0)
    overflow = page.evaluate('''() => {
        const elements = [document.documentElement, ...document.querySelectorAll('main,main *')]
        return elements.filter(el => el.clientWidth && el.scrollWidth > el.clientWidth + 1 &&
            getComputedStyle(el).overflowX === 'visible').map(el => [el.tagName, el.className, el.scrollWidth])
    }''')
    if overflow:
        raise AssertionError((page.viewport_size, page.locator('h1').inner_text(), overflow))


def exercise(page, url, width):
    def tab(name):
        page.locator('nav button').filter(has_text=name).click()

    def button(name):
        return page.get_by_role('button', name=name, exact=True)

    def search_without_submit(label, query):
        field = page.get_by_label(label)
        field.evaluate("""input => {
            window.unexpectedSubmit = false
            input.form.addEventListener('submit', () => { window.unexpectedSubmit = true }, {once: true})
        }""")
        field.fill(query)
        field.press('Enter')
        assert not page.evaluate('window.unexpectedSubmit'), label

    page.goto(url)
    page.locator('[autocomplete=username]').fill('u000')
    page.locator('[autocomplete=current-password]').fill('fixture')
    button('登录管理控制台 →').click()
    expect(page.locator('.overview-stats strong')).to_have_text(['51', '51', '1', '51'])
    check_layout(page)

    tab('账号与权限')
    expect(button('修改权限')).to_have_count(50)
    button('创建账号').click()
    alias = page.locator('.create-user input[pattern]')
    for value, valid in [('a_9.-', True), ('-bad', False), ('a' * 64, False)]:
        alias.fill(value)
        assert alias.evaluate('(input) => input.checkValidity()') == valid
    check_layout(page)
    button('收起').click()
    check_layout(page)
    button('下一页').click()
    expect(button('修改权限')).to_have_count(1)
    target = f'测试账户{width}'
    for _ in range(2):  # A rename followed by a no-op save.
        button('修改权限').click()
        expect(page.locator('fieldset.permission-list')).to_contain_text('resource' * 8)
        search_without_submit('查找资源', 'resource')
        check_layout(page)
        page.get_by_label('显示名称', exact=True).fill(f'  {target}  ')
        with page.expect_response(lambda r: r.url.endswith('/admin/users/u050') and r.request.method == 'PUT'):
            button('保存权限').click()
        expect(button('保存权限')).to_have_count(0)
        expect(page.get_by_text(target, exact=True)).to_be_visible()
    button('第一页').click()
    expect(button('修改权限')).to_have_count(50)
    button('下一页').click()
    expect(page.get_by_text(target, exact=True)).to_be_visible()

    tab('局域网资源')
    button('修改').click()
    expect(button('保存资源')).to_be_visible()
    check_layout(page)
    tab('设备与会话')
    devices = page.get_by_role('region', name='设备登记')
    sessions = page.get_by_role('region', name='有效会话')
    for section in (devices, sessions):
        expect(section.locator('.resource')).to_have_count(50)
    expect(sessions.get_by_text('设备：' + 'd' * 64, exact=True)).to_be_visible()
    check_layout(page)
    for section, label, nd, ns in [(devices, '下一页', 1, 50), (sessions, '下一页', 1, 1), (devices, '第一页', 50, 1)]:
        section.get_by_text(label).click()
        expect(devices.locator('.resource')).to_have_count(nd)
        expect(sessions.locator('.resource')).to_have_count(ns)

    tab('远程桌面')
    expect(page.locator('.remote-stats strong').first).to_have_text('1')
    button('设置授权').click()
    account = page.locator('select').filter(has=page.locator('option[value="u001"]'))
    account.select_option('u001')
    expect(button('保存桌面授权')).to_be_enabled()
    search_without_submit('查找账号', 'u002')
    expect(page.get_by_text('当前授权对象为', exact=False)).to_contain_text('u001')
    expect(account).to_have_value('u001')
    check_layout(page)
    button('查看记录').click()
    expect(page.get_by_text('主控设备：' + 'c' * 64, exact=True)).to_be_visible()
    expect(page.get_by_text('被控端结束', exact=True)).to_be_visible()
    check_layout(page)
    tab('诊断与审计')
    audit = page.get_by_role('table', name='管理审计')
    expect(audit.locator('tbody tr')).to_have_count(100)
    expect(audit.get_by_text('b' * 64)).to_be_visible()
    login = audit.locator('tr').filter(has_text='auth.success').first
    expect(login.locator('td').last).to_have_text(re.compile(r'^[a-f0-9]{64}$'))
    check_layout(page)
    button('更早记录').click()
    expect(button('更早记录')).to_be_disabled()
    expect(audit).not_to_contain_text('user.update')
    button('最新记录').click()
    expect(audit).to_contain_text('user.update')
    tab('站点概览')
    button('退出管理').click()
    expect(page.locator('.login-card')).to_be_visible()
    check_layout(page)


def check_viewport(page, url, width):
    api = url + '/netgo/'
    errors = []
    responses = 0

    def received(response):
        nonlocal responses
        if not response.url.startswith(api):
            return
        responses += 1
        if not response.ok:
            errors.append(f'{response.request.method} {urlsplit(response.url).path}: HTTP {response.status}')

    def failed(request):
        if not request.url.startswith(api):
            return
        # Changing tabs, paging and logout can cancel a superseded read.
        if request.method == 'GET' and request.failure == 'net::ERR_ABORTED':
            return
        errors.append(f'{request.method} {urlsplit(request.url).path}: {request.failure}')

    page.on('pageerror', lambda e: errors.append(str(e)))
    page.on('response', received)
    page.on('requestfailed', failed)
    exercise(page, url, width)
    if not responses or errors:
        raise AssertionError(f'{width}px: {responses} API responses, errors: {errors}')
    print(f'{width}px passed, {responses} API responses')


def run(url, widths):
    if not url.startswith('https://127.0.0.1:'):
        raise ValueError('expected the local test server')
    with sync_playwright() as pw:
        browser = pw.chromium.launch(channel='chrome', headless=True)
        for width in widths:
            page = browser.new_page(viewport={'width': width, 'height': 840}, locale='zh-CN', ignore_https_errors=True)
            try:
                check_viewport(page, url, width)
            finally:
                page.close()
        browser.close()


if __name__ == '__main__':
    run(sys.argv[1], map(int, sys.argv[2:]))
