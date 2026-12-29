import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import test from 'node:test'
import { summarize } from './performance/summary.mjs'

const header='case,pair,arm,ok,ms,cpuMs,wrong,commands,loads,plays,reads,observed,reason'
const normal='single,1,A,1,125,22,0,2,1,1,1,1,none'
const wrong='single,2,A,0,,32,1,1,1,1,1,1,wrong-frame'
const stopped='single,3,A,0,,,0,0,0,0,0,0,setup-error'
const pair=(...rows)=>[header,...rows,...rows.map(r=>r.replace(',A,',',B,'))].join('\n')

test('wrong frames remain in the latency and CPU denominators; missing CPU is never reported as zero',()=>{
  const [a]=summarize(pair(normal,wrong))
  assert.equal(a.correct,1)
  assert.equal(a.wrong,1)
  assert.equal(a.p95Ms,null)
  assert.equal(a.meanCpuMs,27)
  const [b]=summarize(pair(normal,wrong,stopped))
  assert.equal(b.count,3)
  assert.equal(b.setupFailures,1)
  assert.equal(b.meanCpuMs,null)
  assert.equal(b.extraCommands,1)
})

test('the audit rejects missing pairs, duplicate counts and false successes',()=>{
  assert.throws(()=>summarize([header,normal].join('\n')),/Missing pair member/)
  assert.throws(()=>summarize(pair(normal,normal)),/Duplicate/)
  assert.throws(()=>summarize(pair(normal),2),/Truncated/)
  assert.throws(()=>summarize(pair(normal,stopped)),/Missing pair index/)
  assert.throws(()=>summarize(pair(normal.replace('single','double'))),/Missing target screen/)
  assert.throws(()=>summarize(pair(normal.replace('none','wrong-frame'))),/Invalid successful/)
  assert.throws(()=>summarize(pair(normal,wrong.replace('0,,32','0,0,32'))),/Failed frames/)
})

test('the archived first-frame comparisons include every attempt in both arms',()=>{
  for(const [stage,count] of [['initial',30],['final',100]]) {
    const file=new URL('../docs/validation/x07-'+stage+'-pairs.csv',import.meta.url)
    const data=summarize(readFileSync(file,'utf8'),count)
    assert.equal(data.length,10)
    const candidates=data.filter(row=>row.name.endsWith('/B'))
    assert.equal(candidates.reduce((n,r)=>n+r.correct,0),stage==='initial'?149:500)
    assert(candidates.every(row=>!row.extraCommands && !row.wrong))
  }
})
