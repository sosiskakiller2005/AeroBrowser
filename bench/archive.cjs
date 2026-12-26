// Bundle performance evidence without browser profiles, cookies or cache files.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const runs=process.argv.slice(2);
assert(runs.length>0, 'Specify run folder names');
const result=[];
for(const run of runs){
    assert(/^\d{8}-\d{6}$/.test(run));
    const base=path.join(__dirname,'runs',run);
    const [names,...records]=fs.readFileSync(path.join(base,'results.csv'),'utf8').trim().replaceAll('"','').split(/\r?\n/).map(line=>line.split(';'));
    for(const values of records){
        const row=Object.fromEntries(names.map((name,i)=>[name,i<2?values[i]:values[i]?Number(values[i].replace(',','.')):null]));
        assert(['Firefox','AeroBrowser','Edge'].includes(row.Browser));
        const dir=path.join(base,row.Browser+'-'+row.Tabs);
        const samples=JSON.parse(fs.readFileSync(path.join(dir,'samples.json')));
        const events=fs.readFileSync(path.join(dir,'events.jsonl'),'utf8').trim().split(/\r?\n/).map(line=>JSON.parse(line));
        const loads=events.filter(e=>e.name==='load');
        assert.equal(new Set(loads.map(e=>e.id)).size,row.Tabs);
        assert.equal(samples[1].WS,row.WS_MiB);
        assert.equal(samples[1].Private,row.Private_MiB);
        assert.equal(samples[1].Count,row.Pids);
        const cpu=Object.entries(samples[1].Cpu).reduce((sum,[pid,t])=>sum+t-(samples[0].Cpu[pid]||0),0);
        const pct=cpu*100000/(samples[1].Time-samples[0].Time)/require('node:os').cpus().length;
        assert(Math.abs(pct-row.Idle_pct)<0.00051);
        if(row.WS_After!==null){
            assert.equal(samples[2].WS,row.WS_After);
            assert.equal(samples[2].Private,row.Private_After);
            const hides=events.filter(e=>e.name==='hide'&&e.time<=samples[2].Time);
            assert.equal(new Set(hides.map(e=>e.id)).size,row.Tabs-1);
        }
        result.push({run,row,samples,events});
    }
}
fs.mkdirSync(path.join(__dirname,'results'),{recursive:true});
fs.writeFileSync(path.join(__dirname,'results','measurements.json'),JSON.stringify(result,null,2)+'\n');
console.log('Verified rows:',result.length);
