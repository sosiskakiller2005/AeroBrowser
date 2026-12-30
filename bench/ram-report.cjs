// Regenerate the data tables in REPORT.md from the raw local samples.
const assert = require('node:assert/strict');
const fs = require('node:fs');
const read = name => fs.readFileSync(__dirname+'/results/'+name+'.jsonl','utf8').trim().split(/\r?\n/).map(x=>JSON.parse(x));
const modes = {base:'База',adaptive:'Адаптивный',low:'LOW'};
const stats = (rows,key,digits,base) => {
  const values = rows.map(r=>r[key]).sort((a,b)=>a-b);
  assert.equal(values.length,3);
  const mid = values[1];
  const fmt = n=>n.toFixed(digits).replace('.',',');
  const diff = base ? (key==='cpu' ? mid-base : (mid/base-1)*100) : null;
  const delta = diff==null ? '' : ' '+(diff>0?'+':'')+(key==='cpu'?fmt(diff)+' п.п.':diff.toFixed(1).replace('.',',')+'%');
  return [fmt(mid)+' ['+fmt(values[0])+'–'+fmt(values[2])+']'+delta,mid];
};
function table(rows,fields){
  for(const n of [...new Set(rows.map(r=>r.n))].sort((a,b)=>a-b)){
    const baseline={};
    for(const mode in modes){
      const samples=rows.filter(r=>r.n===n&&r.mode===mode);
      const cells=Object.entries(fields).map(([field,decimals])=>{
        const [cell,mid]=stats(samples,field,decimals,baseline[field]);
        baseline[field]??=mid;
        return cell;
      });
      console.log('| '+[n,modes[mode],...cells].join(' | ')+' |');
    }
  }
}
const samples = read('ram-processes');
assert.equal(new Set(samples.map(r=>r.runtime)).size,1);
table(samples.filter(r=>r.mode!=='adaptive'||r.n<20||r.settled),{private:1,ws:1,cpu:3});
console.log();
table(read('ram-latency'),{switch:1,wake:1,reload:1});
console.log();
for (const s of read('ram-cycles').filter(s=>s.stage==='start'||s.stage==='idle')) {
  const raw=read('ram-cycles').filter(r=>r.cycle===s.cycle);
  const mb = b => (b/1048576).toFixed(1).replace('.',',');
  const pair=stage=>{const r=raw.find(x=>x.stage===stage);return r?mb(r.private)+' / '+mb(r.ws):'—'};
  console.log('| '+[s.cycle,pair('open'),pair('closed'),mb(s.private)+' / '+mb(s.ws),mb(s.host),s.count,s.gdi,s.user].join(' | ')+' |');
}
