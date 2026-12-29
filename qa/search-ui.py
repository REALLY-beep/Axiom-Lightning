"""Offline interaction checks for the embedded shell using a local IPC stub."""
from pathlib import Path
from itertools import product
from playwright.sync_api import sync_playwright

with sync_playwright() as automation:
    browser = automation.chromium.launch()
    page = browser.new_page(offline=True)
    page.set_default_timeout(3500)
    errors = []
    page.on("pageerror", lambda error: errors.append(str(error)))
    page.add_init_script("""
      window.model = {type:'state', layout:'tech',theme:'dark',active:1,
          tabs:[{id:1,url:'',title:''}],plugins:[],search:{engine:'duckduckgo',style:'classic'}};
      window.commands = [];
      window.ipc = {postMessage: raw => {
        const msg = JSON.parse(raw);
        window.commands.push(msg);
        if (msg.cmd === 'search_engine') model.search.engine = msg.engine;
        if (msg.cmd === 'search_style') model.search.style = msg.style;
        if (['ready','search_engine','search_style'].includes(msg.cmd))
          setTimeout(() => window.lightning.receive(structuredClone(model)), 1);
      }};
    """)
    page.goto((Path(__file__).resolve().parents[1] / "ui/index.html").as_uri())
    page.wait_for_selector('#addressEngine .logo')
    page.locator('#homeButton').click()
    assert page.evaluate("commands.some(c => c.cmd === 'new_tab')")
    page.evaluate("commands.length=0")
    for name, engine in [('address','google'),('query','yandex'),('address','bing')]:
        if engine == 'bing':
            page.evaluate("""() => {
              model.tabs[0].url='https://example.org/';
              lightning.receive(structuredClone(model));
            }""")
        field = page.locator('#' + name)
        field.fill('abc + свобода & ливень')
        page.locator('#' + name + 'Engine').click()
        if engine == 'bing':
            assert page.evaluate("commands.filter(c => c.cmd === 'layout').at(-1).popup.right > 0")
        page.locator('#engines [data-engine=' + engine + ']').click()
        page.wait_for_selector('#' + name + ':focus')
        assert field.input_value() == 'abc + свобода & ливень'
        field.press('Alt+ArrowDown')
        page.keyboard.press('Escape')
        page.wait_for_selector('#' + name + ':focus')
        assert field.input_value() == 'abc + свобода & ливень'
        assert not page.evaluate("commands.some(c => c.cmd === 'navigate')")
        field.press('Enter')
        assert page.evaluate("commands.filter(c => c.cmd === 'navigate')") == [
            dict(cmd='navigate', input='abc + свобода & ливень')]
        page.evaluate("commands.length = 0")
    page.evaluate("""() => {
      model.tabs[0].url='';
      lightning.receive(structuredClone(model));
    }""")
    count = 0
    for size, layout, theme, style in product([(620,400),(1280,820)],['tech','rail'],['light','dark'],['minimal','rounded','classic']):
        page.set_viewport_size(dict(width=size[0],height=size[1]))
        page.evaluate("""([layout,theme,style]) => {
          model.layout=layout; model.theme=theme; model.search.style=style;
          lightning.receive(structuredClone(model));
        }""", [layout,theme,style])
        for anchor in ('#addressEngine','#queryEngine'):
            page.locator(anchor).click()
            rect = page.locator('#engines').bounding_box()
            assert rect['x'] >= 0 and rect['y'] >= 0 and rect['x'] + rect['width'] <= size[0]
            assert rect['y'] + rect['height'] <= size[1], rect
            page.keyboard.press('Escape')
            page.wait_for_selector('#engines', state='hidden')
            count += 1
        for section in ['appearance','search','plugins','updates']:
            page.evaluate("""section => {
              model.tabs[0].preferences = section;
              lightning.receive(structuredClone(model));
            }""", section)
            assert page.locator('#settings').is_visible()
            assert page.locator('.scroll').evaluate("el => el.scrollWidth <= el.clientWidth")
            assert page.locator('#settings nav').evaluate("el => el.scrollWidth <= el.clientWidth")
        page.evaluate("""() => {
          model.tabs[0].preferences = null;
          lightning.receive(structuredClone(model));
        }""")
    assert not errors, errors
    print('PASS drafts, Escape, Enter, no premature submission, dropdown positions:',count)
    browser.close()
