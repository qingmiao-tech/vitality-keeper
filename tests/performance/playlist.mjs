// Hot metadata, real rendering. No user files, network requests or native configuration writes.
import assert from 'node:assert/strict'
import { launch, openDashboard } from '../browser/fixture.mjs'

const baseline = process.env.VK_BASELINE
assert(baseline, 'Set VK_BASELINE to the v0.2.6 src directory')
const n = Number(process.env.VK_PAIRS || 100)
const browser = await launch()
async function ready(src,count) {
  const page = await openDashboard(browser,{src,count,metadata:true,longNames:true})
  await page.click('#nav-media')
  await page.waitForFunction(n => document.querySelectorAll('.playlist-next-button').length === n, count)
  await page.evaluate(() => {
    window.measure = async index => {
      const target = document.querySelector('#video-playlist').children[index]
      const btn = target.querySelector('.playlist-next-button')
      const first = document.querySelector('.playlist-item')
      const expected = fixture.app.customVideoOrder[index]
      const preview = document.querySelector('#next-video-preview')
      const channel = new MessageChannel()
      const flushed = new Promise(resolve => {channel.port1.onmessage = resolve})
      const start = performance.now()
      btn.click()
      channel.port2.postMessage(0)
      await flushed
      const result = document.querySelector('#video-playlist').children[index]
      const ready = result.getBoundingClientRect().height > 0 && preview.textContent === expected
      const duration = performance.now()-start
      channel.port1.close()
      channel.port2.close()
      if (!ready || fixture.failures.length || document.hidden) throw Error('Failed or hidden selection')
      return {duration,retained:first.isConnected}
    }
  })
  return page
}
try {
  console.log('count,pair,arm,ms,retained')
  for (const count of [7,100,1000,3000]) {
    const pages={A:await ready(baseline,count),B:await ready(undefined,count)}
    for (let i=0; i<n+4; i++) {
      for (const arm of i%2 ? ['B','A'] : ['A','B']) {
        const sample = await pages[arm].evaluate(index => window.measure(index),1+i%2)
        if (i>=4) console.log([count,i-3,arm,sample.duration.toFixed(3),Number(sample.retained)].join(','))
      }
    }
    await pages.B.close()
    await pages.A.close()
  }
} finally {await browser.close()}
