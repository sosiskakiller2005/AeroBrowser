const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const vm = require('node:vm');
const source = fs.readFileSync(path.join(__dirname, '../src/guard.js'), 'utf8');
test('never read values from password fields', () => {
    const secret={type:'password',get value(){throw Error('must never be accessed')}};
    assert.equal(page([secret]).window.__aeroCanDiscard,false);
});
function page(fields = []) {
    const listeners = {};
    const window = { frames: [] };
    const document = { querySelector: () => null, querySelectorAll: () => fields };
    vm.runInNewContext(source, {
        document, window, addEventListener(type, fn) { listeners[type] = fn; }
    });
    return {window, document, listeners};
}

test('untouched document is eligible', () => {
    const {window} = page([{type:'text',value:'',defaultValue:''}]);
    assert.equal(window.__aeroCanDiscard, true);
});
test('a document in transition cannot be discarded', () => {
    const {window,document} = page();
    document.readyState = 'interactive';
    assert.equal(window.__aeroCanDiscard,false);
    document.readyState = 'complete';
    assert.equal(window.__aeroCanDiscard,true);
});
test('editing stays protected even after the DOM is replaced', () => {
    const {window, listeners} = page();
    listeners.input({isTrusted:true});
    assert.equal(window.__aeroCanDiscard, false);
});
test('frame or editor prevents discard', () => {
    const {window,document} = page();
    window.frames.push({});
    assert.equal(window.__aeroCanDiscard, false);
    window.frames.pop();
    document.querySelector=()=>({});
    assert.equal(window.__aeroCanDiscard, false);
});
test('changed form values are protected without input events', () => {
    for(const field of [{type:'checkbox',checked:true,defaultChecked:false},
        {type:'text',value:'draft',defaultValue:''},
        {tagName:'SELECT',options:[{selected:true,defaultSelected:false}]}]) {
        assert.equal(page([field]).window.__aeroCanDiscard,false);
    }
});
test('page with leave handler remains in memory', () => {
    const {window}=page();
    window.onbeforeunload=()=>true;
    assert.equal(window.__aeroCanDiscard, false);
});
