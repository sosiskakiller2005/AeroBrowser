// Verify measurements before comparing the three modes. No profile contents needed.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const input=process.argv[2]||path.join(__dirname,'results/cosmetic-real.json');
const {runs,pages,cores}=JSON.parse(fs.readFileSync(input));
const rows=[];
for(const mode of ['off','network','full']){
  const samples=runs.filter(r=>r.mode===mode&&!r.name.startsWith('blank-'));
  assert.equal(samples.length,2);
  const average=f=>samples.reduce((acc,r)=>acc+f(r),0)/samples.length;
  for(const sample of samples){
    assert.equal(sample.tabs.length,pages.length);
    assert.equal(sample.processes,sample.last.Count);
    assert.equal(sample.Private,sample.last.Private);
    assert.equal(sample.WS,sample.last.WS);
    const delta=Object.entries(sample.last.Cpu).reduce((s,[id,x])=>s+x-(sample.first.Cpu[id]||0),0);
    assert.ok(Math.abs(sample.cpu-delta*100000/sample.elapsedMs/cores)<0.001);
    for(const t of sample.tabs){
      assert.equal(t.status,200);
      assert.ok(t.load_ms>0&&t.network>0);
      if(mode!=='full')assert.equal(t.css_rules,0);
    }
    if(mode==='full') assert.ok(sample.tabs.some(t=>t.css_rules>0));
  }
  const load=pages.map((_,i)=>average(r=>r.tabs[i].load_ms));
  rows.push({mode,WS:average(r=>r.WS),Private:average(r=>r.Private),
    cpu:average(r=>r.cpu),cpuSeconds:average(r=>r.cpuSecondsFirst),
    network:average(r=>r.tabs.reduce((n,t)=>n+t.network,0)),
    load,avg_ms:load.reduce((s,x)=>s+x,0)/pages.length});
}
console.log(JSON.stringify(rows,null,2));
