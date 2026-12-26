// Read the actual PE resource directory. Compare every RT_ICON to its ICO frame.
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const root = path.dirname(__dirname);
const ico = fs.readFileSync(path.join(root,'assets/AeroBrowser.ico'));
const pe = fs.readFileSync(process.argv[2] || path.join(root,'dist/AeroBrowser.exe'));
const u16 = at => pe.readUInt16LE(at);
const u32 = at => pe.readUInt32LE(at);
const header = u32(60);
assert.equal(u32(header),0x4550);
assert.equal(u16(header+4),0x8664);
const opt = header+24;
assert.equal(u16(opt),0x20b);
const sections = opt + u16(header+20);
function offset(rva) {
  for (let i=0;i<u16(header+6);i++) {
    const s = sections+i*40;
    const relative = rva-u32(s+12);
    if (relative>=0 && relative<u32(s+16)) return u32(s+20)+relative;
  }
  throw Error('RVA outside PE');
}
const base = offset(u32(opt+112+2*8));
function entry(at,id) {
  for (let i=0;i<u16(at+12)+u16(at+14);i++) {
    const row = at+16+i*8;
    if (id===undefined || u32(row)===id) return base+(u32(row+4)&0x7fffffff);
  }
  throw Error('Missing resource '+id);
}
function get(type,id) {
  const data = entry(entry(entry(base,type),id));
  const pos = offset(u32(data));
  return pe.subarray(pos,pos+u32(data+4));
}
const group = get(14,101);
const sizes = [16,24,32,48,64,128,256];
assert.equal(group.readUInt16LE(4),sizes.length);
assert.deepEqual(group.subarray(0,6),ico.subarray(0,6));
for (const [i,n] of sizes.entries()) {
  const row = 6+i*14, dir = 6+i*16;
  const frame = get(3,group.readUInt16LE(row+12));
  assert.equal(group[row]||256,n);
  assert.equal(group[row+1]||256,n);
  assert.equal(frame.readUInt32BE(16),n);
  assert.equal(frame.readUInt32BE(20),n);
  const pos = ico.readUInt32LE(dir+12);
  assert.ok(frame.equals(ico.subarray(pos,pos+ico.readUInt32LE(dir+8))));
}
console.log('PASS AeroBrowser.exe x64 RT_GROUP_ICON 101 + RT_ICON', sizes.join(', '));
