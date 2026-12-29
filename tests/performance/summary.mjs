import assert from 'node:assert/strict'
import fs from 'node:fs'
import {pathToFileURL} from 'node:url'

const header = 'case,pair,arm,ok,ms,cpuMs,wrong,commands,loads,plays,reads,observed,reason'

// These CSVs contain only the fixed identifiers and numeric columns above.
export function summarize(input, expectedPairs) {
  const [columns,...lines]=input.trim().split(/\r?\n/)
  assert.equal(columns,header)
  assert(lines.length,'No observations')
  const keys=columns.split(',')
  const groups=new Map()
  const seen=new Set()
  for(const line of lines) {
    const fields=line.split(',')
    assert.equal(fields.length,keys.length)
    const row=Object.fromEntries(keys.map((key,i)=>[key,fields[i]]))
    assert(['A','B'].includes(row.arm) && /^[1-9]\d*$/.test(row.pair))
    assert(['single','double','theme','repeat','refused'].includes(row.case))
    const name=row.case+'/'+row.arm
    const id=name+'/'+row.pair
    assert(!seen.has(id),'Duplicate pair member: '+id)
    seen.add(id)
    assert(/^[01]$/.test(row.ok) && /^[01]$/.test(row.wrong))
    for (const key of ['commands','loads','plays','reads','observed']) assert(/^\d+$/.test(row[key]),key)
    assert(row.cpuMs==='' || /^\d+$/.test(row.cpuMs))
    if(row.ok==='1') {
      assert(row.wrong==='0' && row.reason==='none' && /^\d+$/.test(row.ms),'Invalid successful frame: '+id)
      assert.equal(+row.observed,row.case==='single'?1:2,'Missing target screen: '+id)
    } else {
      assert(row.ms==='' && row.reason!=='none','Failed frames must not have a latency: '+id)
    }
    if(!groups.has(name)) groups.set(name,[])
    groups.get(name).push(row)
  }
  return [...groups].map(([name,rows])=>{
    const count=rows.length
    if(expectedPairs!==undefined) assert.equal(count,expectedPairs,'Truncated series: '+name)
    for(const row of rows) {
      const other=row.case+'/'+(row.arm==='A'?'B':'A')+'/'+row.pair
      assert(seen.has(other),'Missing pair member: '+other)
      assert(+row.pair<=count,'Missing pair index: '+name)
    }
    const sum=key=>rows.reduce((a,r)=>a+Number(r[key]),0)
    // A failure has no correct frame, not a zero-duration frame.
    const times=rows.map(r=>r.ok==='1'?+r.ms:Infinity).sort((a,b)=>a-b)
    const percentile=p=>{
      const t=times[Math.ceil(p*count)-1]
      return Number.isFinite(t)?t:null
    }
    return {name,count,correct:sum('ok'),wrong:sum('wrong'),setupFailures:rows.filter(r=>r.reason==='setup-error').length,
      medianMs:percentile(.5),p95Ms:percentile(.95),
      meanCpuMs:rows.every(r=>r.cpuMs!==''&&Number.isFinite(+r.cpuMs))?Number((sum('cpuMs')/count).toFixed(1)):null,
      extraCommands:rows.reduce((a,r)=>a+Math.max(0,Number(r.commands)-1),0),
      sourceAssignments:sum('loads'),plays:sum('plays'),initialReads:sum('reads')}
  })
}

if (process.argv[1] && import.meta.url===pathToFileURL(process.argv[1]).href) {
  const expected=process.argv[3]===undefined?undefined:Number(process.argv[3])
  console.table(summarize(fs.readFileSync(process.argv[2],'utf8'),expected))
}
