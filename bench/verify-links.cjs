// Reads only the fresh test profile supplied by links.ps1.
const { DatabaseSync } = require('node:sqlite');
const assert = require('node:assert/strict');
const path = require('node:path');
const fs = require('node:fs');
const [profile, base, phase, https] = process.argv.slice(2);
const db = new DatabaseSync(path.join(profile, 'browser.sqlite3'), {readOnly: true});
const rows = db.prepare('select url,title,group_id,active from tabs order by pos').all();
const groups = db.prepare('select id,name,collapsed from tab_groups').all();
const urls = rows.map(r => r.url);
const active = rows.filter(r => r.active);
assert.equal(active.length, 1);
const url = i => base + '/page/' + i;
if (phase === 'simultaneous') {
  assert.deepEqual(urls.sort(), [31,32,33,34,35,36].map(url).sort());
} else {
  assert.equal(groups.length, 1);
  assert.equal(groups[0].name, 'Links');
  assert.equal(groups[0].collapsed, 1);
  assert.ok(rows.slice(0,2).every(t => t.group_id === groups[0].id));
  assert.deepEqual(urls.slice(0,2), [url(1), url(2)]);
  assert.ok(rows.slice(2).every(t => t.group_id === null));
  if (phase === 'warm') {
    assert.equal(urls[2], url(3));
    assert.deepEqual(urls.slice(3,9).sort(), [4,5,6,7,8,9].map(url).sort());
    assert.deepEqual(urls.slice(9,11), [url(10), url(11)]);
    if (!https) assert.equal(urls.length,11);
  }
  if (https) {
    const expected = phase === 'warm' ? 'https://example.com/' : 'https://example.org/';
    assert.equal(active[0].url, expected);
    assert.equal(urls.length, phase === 'warm' ? 12 : 13);
    const traffic = JSON.parse(fs.readFileSync(path.join(profile, 'traffic-'+urls.indexOf(expected)+'.json')));
    console.log(expected, 'HTTP status', traffic.status);
    assert.equal(traffic.status, 200);
  }
}
console.log(phase, 'tabs', rows.length, 'groups', groups.length, 'active', active[0].url);
db.close();
