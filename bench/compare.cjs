// Verify three comparable local runs. Do not copy any profile data into the report.
const assert=require('node:assert/strict');
const fs=require('node:fs');
const path=require('node:path');
const os=require('node:os');
const {DatabaseSync}=require('node:sqlite');
const runs=process.argv.slice(2);
assert.equal(runs.length,3,'Expected run names for 0.1.0, 0.2.0 and 0.2.0 collapsed');
const output=[];
function records(filename){
    const [names,...rows]=fs.readFileSync(filename,'utf8').trim().replaceAll('"','').split(/\r?\n/).map(line=>line.split(';'));
    return rows.map(fields=>Object.fromEntries(names.map((name,i)=>[name,fields[i]===''?null:name==='Browser'?fields[i]:Number(fields[i].replace(',','.'))])));
}
for(const [i,run] of runs.entries()){
    assert(/^\d{8}-\d{6}$/.test(run));
    const base=path.join(__dirname,'runs',run);
    const data=records(path.join(base,'results.csv'));
    const restores=i===2?records(path.join(base,'restore.csv')):[];
    assert.deepEqual(data.map(x=>x.Tabs).sort((a,b)=>a-b),i===2?[5,10,20]:[1,5,10,20]);
    for(const row of data){
        assert.equal(row.Browser,'AeroBrowser');
        const dir=path.join(base,'AeroBrowser-'+row.Tabs);
        const samples=JSON.parse(fs.readFileSync(path.join(dir,'samples.json')));
        const log=fs.readFileSync(path.join(dir,'events.jsonl'),'utf8').trim().split(/\r?\n/).map(line=>JSON.parse(line));
        const [start,end]=samples;
        const loads=log.filter(e=>e.name==='load'&&e.time<=start.Time);
        assert.equal(new Set(loads.map(e=>e.id)).size,row.Tabs);
        assert.equal(log.filter(e=>e.name==='hide'&&e.time<end.Time).length,0);
        const cpu=Object.entries(end.Cpu).reduce((sum,[pid,t])=>sum+t-(start.Cpu[pid]||0),0);
        const pct=cpu*100000/(end.Time-start.Time)/os.cpus().length;
        assert(Math.abs(pct-row.Idle_pct)<0.00051);
        assert.equal(end.Count,row.Pids);assert.equal(end.WS,row.WS_MiB);assert.equal(end.Private,row.Private_MiB);
        const db=new DatabaseSync(path.join(dir,'profile','browser.sqlite3'),{readOnly:true});
        assert.equal(db.prepare('SELECT count(*) AS n FROM tabs').get().n,row.Tabs);
        assert.equal(db.prepare('SELECT count(*) AS n FROM tabs WHERE active=1').get().n,1);
        let restore=null;
        if(i===2){
            assert.equal(db.prepare('SELECT count(*) AS n FROM tabs t JOIN tab_groups g ON t.group_id=g.id WHERE g.collapsed=1 AND g.saved_pos IS NULL').get().n,row.Tabs);
            restore=restores.find(x=>x.Tabs===row.Tabs);
            assert.equal(restore.Loads,1);
            const second=log.filter(e=>e.time>=restore.Restart&&e.name==='load');
            assert.equal(second.length,1);assert.equal(second[0].id,'1');
        }
        db.close();
        row.Version=i===0?'0.1.0':'0.2.0';
        output.push({run,collapsed:i===2,row,samples,restore,events:log});
    }
}
fs.mkdirSync(path.join(__dirname,'results'),{recursive:true});
fs.writeFileSync(path.join(__dirname,'results','comparison-0.2.json'),JSON.stringify(output,null,2)+'\n');
console.log('Verified:',output.length,'runs,',output.filter(x=>x.restore).length,'restarts');
