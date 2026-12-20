// The same JS runs in pleamar's layer and in Chromium: a text summary of what is in the page now.
(function () {
  var out = [];
  function vis(e) {
    var cs = getComputedStyle(e);
    return cs.display === 'none' || cs.visibility === 'hidden';
  }
  function walk(e, depth) {
    if (e.tagName === 'SCRIPT' || e.tagName === 'STYLE') return;
    var d = '';
    var tag = e.tagName.toLowerCase();
    var id = e.id ? '#' + e.id : '';
    var cls = e.classList && e.classList.length ? '.' + Array.prototype.slice.call(e.classList).sort().join('.') : '';
    var own = '';
    for (var n = e.firstChild; n; n = n.nextSibling) if (n.nodeType === 3) own += n.nodeValue;
    own = own.replace(/\s+/g, ' ').trim();
    var extra = '';
    if (tag === 'input' || tag === 'textarea' || tag === 'select') {
      extra += ' value=' + JSON.stringify(e.value);
      if (e.type === 'checkbox' || e.type === 'radio') extra += ' checked=' + !!e.checked;
    }
    if (vis(e)) extra += ' HIDDEN';
    out.push(new Array(depth + 1).join(' ') + tag + id + cls + extra + (own ? ' "' + own + '"' : ''));
    for (var c = e.firstElementChild; c; c = c.nextElementSibling) walk(c, depth + 1);
  }
  walk(document.body, 0);
  return out.join('\n');
})()
