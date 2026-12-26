const vm = require('node:vm');
const fs = require('node:fs');
const path = require('node:path');
const assert = require('node:assert/strict');
const test = require('node:test');
const source = name => fs.readFileSync(path.join(__dirname,'../src/shield',name),'utf8');

test('stale navigation, reapplication and removal preserve page styles',()=>{
  const url='https://example.test/';
  const original={};
  const document={contentType:'text/html',adoptedStyleSheets:[original]};
  let replacements=0;
  class CSSStyleSheet{
    replaceSync(text){this.cssRules=[text];replacements++}
  }
  const install=vm.runInNewContext(source('style.js'),{location:{href:url},document,CSSStyleSheet});
  const css='.ad-slot{display:none!important}';
  assert.equal(install(url+'old',css,'1'),0);
  assert.equal(install(url,css,'1'),1);
  assert.equal(install(url,css,'1'),1);
  assert.equal(replacements,1);
  assert.equal(document.adoptedStyleSheets.length,2);
  assert.equal(install(url,'.other{display:none!important}','2'),1);
  assert.equal(document.adoptedStyleSheets.length,2);
  assert.equal(install(url,'','3'),0);
  assert.deepEqual(document.adoptedStyleSheets,[original]);
});

test('class and ID collection is bounded and does not read form or text values',()=>{
  let nodes=0;
  const document={contentType:'text/html',createTreeWalker:()=>({nextNode(){
    nodes++;
    return {get value(){throw Error('form')},get textContent(){throw Error('text')},
            id:'id'+nodes,classList:['item','label'+nodes,'x'.repeat(100)]};
  }})};
  const [classes,ids]=vm.runInNewContext(source('scan.js'),{document,NodeFilter:{SHOW_ELEMENT:1}});
  assert.ok(classes.includes('item') && ids.includes('id1'));
  assert.ok(nodes<=12000 && classes.length<=2048 && ids.length<=2048);
  assert.ok(!classes.includes('x'.repeat(100)));
});
