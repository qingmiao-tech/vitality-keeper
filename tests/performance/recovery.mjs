// Keep a single retry pending and repeat the same user intent in one task.
// Count API calls, not decoders. No media from the user's library is required.
import assert from 'node:assert/strict'
import { fileURLToPath } from 'node:url'
import { launch } from '../browser/fixture.mjs'
import { openBreak } from '../browser/break-fixture.mjs'

const merged=process.env.VK_MERGED_SRC
assert(merged,'Set VK_MERGED_SRC to the source directory of merge commit 1e8f3e0')
const current=fileURLToPath(new URL('../../src/',import.meta.url))
const browser=await launch()
try {
  console.log('arm,clicks,retryCalls,sourceAssignments,readyReceipts')
  for(const [arm,src] of [['before',merged],['after',current]]) {
    process.env.VK_SOURCE=src
    const page=await openBreak(browser,{reject:1,holdRecovery:true,muted:true})
    try {
      await page.waitForSelector('#audio-recover-overlay')
      const retries=await page.evaluate(()=>{
        const button=document.getElementById('audio-recover-overlay')
        const previous=fixture.plays
        for(let i=0;i<100;i++) button.click()
        const delta=fixture.plays-previous
        fixture.allowPlayback()
        return delta
      })
      await page.waitForFunction(()=>document.querySelector('video').currentTime>0.2 && fixture.state.readyScreens>0)
      const [sources,ready]=await page.evaluate(()=>[fixture.sources,fixture.actions.filter(a=>a.kind==='ready').length])
      console.log([arm,100,retries,sources,ready].join(','))
      assert.equal(sources,1)
      assert.equal(ready,1)
      if(arm==='after') assert.equal(retries,1)
    } finally {await page.close()}
  }
} finally {await browser.close()}
