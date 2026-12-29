import assert from 'node:assert/strict'
import { test, before, after } from 'node:test'
import { launch, openDashboard } from './fixture.mjs'

let browser
before(async () => { browser = await launch() })
after(async () => { await browser?.close() })

test('the selected row survives an unrelated edit and the active preview follows automatic advancement', async t => {
  const page = await openDashboard(browser)
  t.after(() => page.close())
  await page.locator('#nav-media').click()
  const row = page.locator('.playlist-item').nth(1)
  const first = await page.locator('.playlist-item').first().elementHandle()
  await row.locator('.playlist-next-button').click()
  await page.waitForFunction(() => document.querySelector('#next-video-preview').textContent === 'exercise-2.mp4')
  assert.equal(await first.evaluate(node => node.isConnected), true)
  await page.locator('#nav-theme').click()
  await page.locator('[data-theme-val="light"]').click()
  await page.waitForFunction(() => window.fixture.app.theme === 'light')
  assert.equal(await page.evaluate(() => window.fixture.app.nextVideoPath), 'exercise-2.mp4')
  await page.locator('#nav-media').click()
  await page.evaluate(() => window.fixture.save({nextVideoPath:'exercise-3.mp4'}))
  await page.waitForFunction(() => document.querySelector('.is-next').dataset.path === 'exercise-3.mp4')
  assert.equal(await page.locator('.playlist-badge').count(), 1)
  assert.deepEqual(await page.evaluate(() => window.fixture.failures), [])
})

test('right-click does not control the window and only one launch request is pending', async t => {
  const page = await openDashboard(browser)
  t.after(() => page.close())
  await page.locator('#btn-wc-maximize').click({button: 'right'})
  assert.equal(await page.evaluate(() => window.fixture.calls.control_window || 0), 0)
  await page.evaluate(() => { window.fixture.delay = 1200 })
  const start = page.locator('#btn-start-break-now')
  await start.click()
  assert.equal(await start.getAttribute('aria-busy'), 'true')
  await page.waitForTimeout(260)
  await start.evaluate(node => node.click())
  assert.equal(await page.evaluate(() => window.fixture.calls.start_break_now_command), 1)
  await page.waitForFunction(() => !document.querySelector('#btn-start-break-now').disabled)
})

test('all-disabled fallback, focus, keyboard order and one enabled item remain consistent', async t => {
  const page = await openDashboard(browser, { count: 2, width: 800, height: 600 })
  t.after(() => page.close())
  await page.locator('#nav-media').click()
  const inputs = page.locator('.playlist-item input')
  await inputs.first().uncheck()
  await page.waitForFunction(() => document.querySelector('.is-next')?.dataset.path === 'exercise-2.mp4')
  await inputs.last().uncheck()
  await page.waitForFunction(() => document.querySelector('#playlist-message').textContent.includes('全部停用'))
  assert.equal(await page.locator('.is-next').count(), 0)
  assert.match(await page.locator('#break-strategy-summary').innerText(), /固定/)
  await inputs.last().check()
  await page.waitForFunction(() => document.querySelector('.is-next')?.dataset.path === 'exercise-2.mp4')
  await page.locator('.drag-handle').last().press('Alt+ArrowUp')
  await page.waitForFunction(() => window.fixture.app.customVideoOrder[0] === 'exercise-2.mp4')
  assert.equal(await page.locator('.playlist-item').first().getAttribute('data-path'), 'exercise-2.mp4')
  assert.equal(await page.locator('.playlist-item').first().locator('input').isChecked(), true)
  assert.equal(await page.evaluate(() => document.activeElement.classList.contains('drag-handle')), true)
  assert.deepEqual(await page.evaluate(() => window.fixture.failures), [])
})

test('uncommitted settings are rolled back in the UI on write failure', async t => {
  const page = await openDashboard(browser)
  t.after(() => page.close())
  await page.evaluate(() => { window.fixture.reject = 'update_app_config' })
  await page.locator('#setting-strict-mode').evaluate(input => input.click())
  await page.locator('#notice-text').waitFor({state: 'visible'})
  assert.equal(await page.locator('#setting-strict-mode').isChecked(), false)
  assert.equal(await page.locator('#setting-strict-mode').isEnabled(), true)
  assert.deepEqual(await page.evaluate(() => window.fixture.failures), [])
})

test('T1: dashboard keeps ticking between sparse events, resyncs after leaving home, and ignores a late reply', async t => {
  const page = await openDashboard(browser)
  t.after(() => page.close())
  const clock = page.locator('#timer-display')
  await page.waitForFunction(() => document.getElementById('timer-display').textContent === '44:59')
  await page.click('#nav-system')
  const before = await clock.textContent()
  await page.waitForTimeout(1200)
  assert.equal(await clock.textContent(), before)
  await page.evaluate(() => { fixture.timer = {sampledMonoMs:90000,remaining:1234,focusLeftMs:1234000} })
  await page.click('#nav-home')
  await page.waitForFunction(() => document.getElementById('timer-display').textContent === '20:34')
  await page.evaluate(() => fixture.handlers['timer-tick']({payload:{sampledMonoMs:80000,remaining:0}}))
  assert.equal(await clock.textContent(),'20:34')
})

test('the updater cannot change releases, apply stale progress or install a rejected signature', async t => {
  const page = await openDashboard(browser)
  t.after(() => page.close())
  await page.click('#nav-system')
  await page.evaluate(() => { fixture.update = {available:true,version:'1.2.3',notes:'Release'} })
  await page.click('#btn-check-updates')
  await page.click('#btn-install-update')
  await page.waitForFunction(() => fixture.installVersion === '1.2.3')
  assert.equal(await page.locator('#btn-check-updates').isDisabled(),true)
  await page.evaluate(() => {
    const emit = (stage,percent,version='1.2.3') => fixture.handlers['update-download-progress']({payload:{stage,percent,version}})
    emit('downloading',64)
    emit('verifying',100)
    emit('downloading',90)
    emit('installing',100,'1.2.4')
  })
  assert.match(await page.locator('#update-status-text').textContent(), /验证/)
  await page.evaluate(() => fixture.invalid())
  await page.waitForFunction(() => !document.querySelector('#btn-check-updates').disabled)
  assert.match(await page.locator('#update-status-notes').textContent(), /签名无效/)
  assert.equal(await page.locator('#btn-install-update').isVisible(),false)
  assert.equal(await page.evaluate(() => fixture.calls.install_update),1)
  await page.evaluate(() => { fixture.reject = 'check_for_updates' })
  await page.click('#btn-check-updates')
  await page.click('#nav-home')
  await page.click('#btn-start-break-now')
  assert.equal(await page.evaluate(() => fixture.calls.start_break_now_command),1)
})

test('language picker is keyboard accessible, announces native names, and keeps RTL focus', async t => {
  const page = await openDashboard(browser, {width:800,height:600})
  t.after(() => page.close())
  await page.click('#nav-system')
  const trigger = page.locator('#setting-language-trigger')
  await trigger.press('ArrowDown')
  assert.equal(await page.evaluate(() => document.activeElement.lang), 'zh-CN')
  await page.keyboard.press('End')
  assert.equal(await page.evaluate(() => document.activeElement.lang), 'ar')
  await page.keyboard.press('Enter')
  await page.waitForFunction(() => document.documentElement.dir === 'rtl')
  assert.equal(await page.evaluate(() => document.activeElement.id), 'setting-language-trigger')
  await trigger.press('Enter')
  await page.keyboard.press('ArrowUp')
  assert.equal(await page.evaluate(() => document.activeElement.lang), 'en-US')
  await page.keyboard.press('Escape')
  assert.equal(await trigger.getAttribute('aria-expanded'),'false')
  assert.equal(await page.evaluate(() => fixture.app.language),'ar')
})

test('a long playlist keeps at least three full rows and accessible actions at supported sizes', async t => {
  for (const [width,height,language] of [[800,600,'zh-CN'],[800,600,'ar'],[1024,720,'en-US'],[1440,900,'zh-CN']]) {
    const page = await openDashboard(browser,{width,height,language,longNames:true})
    t.after(() => page.close())
    await page.click('#nav-media')
    await page.waitForSelector('.playlist-title')
    const metrics = await page.evaluate(() => {
      const list=document.querySelector('#video-playlist')
      const box=list.getBoundingClientRect()
      const visible=[...list.children].filter(item => {
        const row=item.getBoundingClientRect()
        return row.top >= box.top && row.bottom <= box.bottom
      })
      return {visible:visible.length, overflow:list.scrollWidth - list.clientWidth, height:box.height,
        usable:visible.every(item => item.querySelector('.playlist-title').title && item.querySelector('button.playlist-next-button').getAttribute('aria-label'))}
    })
    assert.ok(metrics.visible >= 3 && metrics.overflow <= 1 && metrics.usable,JSON.stringify({width,language,...metrics}))
  }
})

test('U1: native window buttons fire once per mouse, touch and keyboard activation including two rapid clicks', async t => {
  const page = await openDashboard(browser,{touch:true})
  t.after(() => page.close())
  const full = page.locator('#btn-wc-maximize')
  await full.click({button:'right'})
  await full.click()
  assert.equal(await full.getAttribute('aria-pressed'),'true')
  assert.equal(await full.getAttribute('aria-label'),'退出全屏')
  await full.press('Enter')
  assert.equal(await full.getAttribute('aria-pressed'),'false')
  await full.evaluate(async button => {
    button.click()
    await new Promise(resolve => setTimeout(resolve,50))
    button.click()
  })
  await page.tap('#btn-wc-minimize')
  await page.locator('#btn-wc-close').press('Space')
  assert.deepEqual(await page.evaluate(() => fixture.windowOps),[
    'toggle-fullscreen','toggle-fullscreen','toggle-fullscreen','toggle-fullscreen','minimize','hide'
  ])
})

test('Q2: when a queue event is lost, a mismatched snapshot causes one readback, never a stuck list',async t => {
  const page=await openDashboard(browser)
  t.after(()=>page.close())
  await page.click('#nav-media')
  await page.waitForSelector('.playlist-item.is-next')
  await page.click('#nav-system')
  await page.evaluate(()=>{
    fixture.app.queueRevision++
    fixture.app.revision++
    fixture.app.nextVideoPath='exercise-5.mp4'
  })
  await page.click('#nav-media')
  await page.waitForFunction(()=>document.getElementById('next-video-preview').textContent==='exercise-5.mp4')
  assert.equal(await page.locator('#video-playlist').getAttribute('aria-busy'),null)
  assert.equal(await page.evaluate(()=>fixture.calls.get_app_config),2)
  assert.equal(await page.locator('.playlist-item.is-next').count(),1)
})

test('hiding the native dashboard suspends work even if WebView visibility is stale',async t => {
  const page=await openDashboard(browser)
  t.after(()=>page.close())
  const visible=value=>page.evaluate(show=>fixture.handlers['dashboard-visibility']({payload:show}),value)
  await visible(false)
  const before=await page.locator('#timer-display').textContent()
  await page.waitForTimeout(1300)
  assert.equal(await page.locator('#timer-display').textContent(),before)
  await page.evaluate(()=> {fixture.timer={remaining:100,focusLeftMs:100000}})
  await visible(true)
  await page.waitForFunction(()=>document.getElementById('timer-display').textContent === '01:40')
  await page.click('#nav-media')
  await page.waitForSelector('.playlist-item.is-next')
  const reads=await page.evaluate(()=>fixture.calls.get_video_library_snapshot)
  await visible(false)
  await page.evaluate(()=>fixture.handlers['queue-preview-invalidated']({}))
  assert.equal(await page.evaluate(()=>fixture.calls.get_video_library_snapshot),reads)
  await visible(true)
  await page.waitForFunction(n=>fixture.calls.get_video_library_snapshot===n+1,reads)
})

test('a pending break can report progress without moving the button or following stats',async t=>{
  const page=await openDashboard(browser)
  t.after(()=>page.close())
  for(const width of [800,1024]){
    await page.setViewportSize({width,height:720})
    const positions=await page.evaluate(()=>{
      const read=()=>['#btn-start-break-now','.stats-grid'].map(s=>document.querySelector(s).getBoundingClientRect().top)
      const before=read()
      fixture.handlers['break-opening']({payload:{ready:1,total:2}})
      const pending=read()
      const status=document.getElementById('launch-status').textContent
      fixture.handlers['break-opening']({payload:{ready:2,total:0}})
      return {before,pending,after:read(),status}
    })
    assert.match(positions.status,/1\s*\/\s*2/)
    assert.deepEqual(positions.before,positions.pending)
    assert.deepEqual(positions.before,positions.after)
  }
})

test('a recovered display clears only the stale display warning', async t=>{
  const page=await openDashboard(browser)
  t.after(()=>page.close())
  const state=await page.evaluate(()=>{
    const warning=key=>fixture.handlers['runtime-warning']({payload:key})
    const ready=()=>fixture.handlers['break-opening']({payload:{ready:0,total:0}})
    const notice=document.getElementById('app-notice')
    warning('home.incomplete')
    ready()
    const cleared=notice.hidden
    warning('settings.protected')
    ready()
    return [cleared,notice.hidden,notice.dataset.key]
  })
  assert.deepEqual(state,[true,false,'settings.protected'])
})
