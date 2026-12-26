// Use a document-local constructed stylesheet. Do not remove any page nodes.
((url, css, digest) => {
  if (location.href !== url || document.contentType !== 'text/html') return 0;
  const key = Symbol.for('AeroBrowser.cosmeticSheet');
  const previous = document[key];
  if (!css && !previous) return 0;
  if (css && previous && previous[key] === digest && document.adoptedStyleSheets.includes(previous)) {
    return previous.cssRules.length;
  }
  const sheet = css ? new CSSStyleSheet() : null;
  if (sheet) { sheet.replaceSync(css); sheet[key] = digest; }
  const own = document.adoptedStyleSheets.filter(s => s !== previous);
  if (sheet) own.push(sheet);
  document.adoptedStyleSheets = own;
  document[key] = sheet;
  return sheet ? sheet.cssRules.length : 0;
})
