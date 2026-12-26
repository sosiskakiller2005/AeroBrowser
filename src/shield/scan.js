// No page messaging, observers, form contents or URL collection.
(() => {
  if (document.contentType !== 'text/html') return null;
  const classes = new Set(), ids = new Set();
  const walker = document.createTreeWalker(document, NodeFilter.SHOW_ELEMENT);
  let budget = 48000;
  function collect(set, token) {
    if (token && token.length <= 96 && set.size < 2048 && !set.has(token)) {
      set.add(token);
      budget -= token.length + 3;
    }
  }
  for (let n = 0; n < 12000 && budget > 0; ++n) {
    const node = walker.nextNode();
    if (!node) break;
    collect(ids, node.id);
    const list = node.classList;
    for (let j = 0, end = Math.min(24, list.length); j < end; ++j) collect(classes, list[j]);
  }
  return [[...classes], [...ids]];
})()
