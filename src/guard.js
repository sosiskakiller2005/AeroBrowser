(() => {
    // Never access password values. Only an eligibility flag leaves the page.
    let edited = false;
    const mark = event => { if (event.isTrusted) edited = true; };
    for (const type of ['beforeinput','input','change','paste','drop','compositionstart','cut']) {
        addEventListener(type, mark, true);
    }
    Object.defineProperty(window, '__aeroCanDiscard', {
        get() {
            if (edited || (document.readyState && document.readyState !== 'complete') ||
                window.frames.length || document.designMode === 'on' ||
                document.querySelector('iframe,object,embed,canvas,input[type=password],[contenteditable]:not([contenteditable=false])') ||
                window.onbeforeunload) return false;
            for (const el of document.querySelectorAll('input,textarea,select')) {
                if (el.type === 'password') return false;
                if (el.tagName === 'SELECT') {
                    if (Array.from(el.options).some(o => o.selected !== o.defaultSelected)) return false;
                } else if (el.type !== 'hidden' && (el.value !== el.defaultValue ||
                    (el.type === 'checkbox' || el.type === 'radio') && el.checked !== el.defaultChecked)) return false;
            }
            return true;
        }
    });
})();
