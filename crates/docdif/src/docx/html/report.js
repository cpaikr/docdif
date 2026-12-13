(function () {
  'use strict';
  var body = document.body;
  // What each difference is, by number: the report's own words.
  var words = body.getAttribute('data-l');
  words = words ? words.split('|') : [];
  var total = words.length, cur = -1, lit = [];
  var pos = document.getElementById('pos'), what = document.getElementById('what');
  var only = document.getElementById('only'), toc = document.getElementById('toc'), tocbtn = document.getElementById('tocbtn');
  var bar = document.querySelector('.bar'), folds = [].slice.call(document.querySelectorAll('details.fold'));
  var links = [].slice.call(toc.querySelectorAll('a'));

  // Sticky parts sit under the bar, whose height depends on the window.
  function head() {
    var ctl = getComputedStyle(bar).position === 'sticky' ? bar : document.querySelector('.ctl');
    document.documentElement.style.setProperty('--head', ctl.offsetHeight + 'px');
  }
  head();
  window.addEventListener('resize', head);

  function numbers(el) { return el.getAttribute('data-c').split(' ').map(Number); }
  function reveal(el) {
    for (var p = el.parentElement; p; p = p.parentElement) if (p.tagName === 'DETAILS') p.open = true;
  }
  // Rows off screen have estimated heights until drawn, so a jump may land
  // beside the target; jump again until drawing its neighbours no longer
  // moves it. A later jump ends this one.
  var jump = 0;
  function show(el, block) {
    var mine = ++jump, frames = 0, still = 0;
    (function go() {
      if (mine !== jump) return;
      var before = el.getBoundingClientRect().top;
      el.scrollIntoView({ block: block, inline: 'nearest' });
      still = Math.abs(el.getBoundingClientRect().top - before) < 1 ? still + 1 : 0;
      if (still < 3 && ++frames < 20) requestAnimationFrame(go);
    })();
  }
  // The outline entry an element is under: the last whose target is not
  // after it.
  function here(el) {
    var lo = 0, hi = links.length;
    while (lo < hi) {
      var mid = (lo + hi) >> 1, target = document.querySelector(links[mid].getAttribute('href'));
      if (target === el || target.contains(el) || (target.compareDocumentPosition(el) & Node.DOCUMENT_POSITION_FOLLOWING)) lo = mid + 1;
      else hi = mid;
    }
    links.forEach(function (a, k) {
      if (k === lo - 1) a.setAttribute('aria-current', 'location'); else a.removeAttribute('aria-current');
    });
    follow();
  }
  // Scrolls the outline, if it shows, to its current entry.
  function follow() {
    var a = toc.querySelector('[aria-current]');
    if (!a || !toc.clientHeight) return;
    var top = a.offsetTop;
    if (top < toc.scrollTop || top + a.offsetHeight > toc.scrollTop + toc.clientHeight) toc.scrollTop = top - toc.clientHeight / 3;
  }
  function select(n, scroll) {
    cur = n;
    lit.forEach(function (el) { el.classList.remove('cur'); });
    lit = [].slice.call(document.querySelectorAll('[data-c~="' + n + '"]'));
    lit.forEach(function (el) { el.classList.add('cur'); });
    pos.textContent = (n + 1) + ' / ' + total;
    what.textContent = words[n];
    // Where the other document has it, or the base when only it does.
    var marks = lit.filter(function (el) { return !el.classList.contains('tag'); });
    var at = marks.filter(function (el) { return el.closest('.o'); })[0] || marks[0] || lit[0];
    if (!at) return;
    reveal(at);
    if (scroll) show(at, at.offsetHeight > window.innerHeight * 0.7 ? 'start' : 'center');
    else jump++;
    here(at);
  }
  function step(d) {
    if (!total) return;
    // On a narrow window it would cover where this leads.
    outline(false);
    select(cur < 0 ? (d > 0 ? 0 : total - 1) : (cur + d + total) % total, true);
  }
  document.getElementById('next').onclick = function () { step(1); };
  document.getElementById('prev').onclick = function () { step(-1); };

  only.checked = true;
  only.onchange = function () {
    folds.forEach(function (d) { d.open = !only.checked; });
    if (cur >= 0) select(cur, true);
  };
  function outline(open) {
    // On a narrow window it opens under the controls, wherever they are.
    if (open) document.documentElement.style.setProperty('--under', document.querySelector('.ctl').getBoundingClientRect().bottom + 'px');
    body.classList.toggle('toc', open);
    tocbtn.setAttribute('aria-expanded', String(open));
    if (open) follow();
  }
  tocbtn.onclick = function () { outline(!body.classList.contains('toc')); };

  document.addEventListener('click', function (e) {
    var a = e.target.closest('a[href^="#"]');
    if (a) {
      // The browser moves there; what hides it opens first.
      var to = document.querySelector(a.getAttribute('href'));
      reveal(to);
      outline(false);
      here(to);
      setTimeout(function () { show(to, 'start'); }, 0);
      return;
    }
    var t = e.target.closest('[data-c]');
    if (!t || String(window.getSelection())) return;
    // Clicking again goes on to the next difference in the same place.
    var list = numbers(t), k = list.indexOf(cur);
    select(list[(k + 1) % list.length], false);
  });

  // The letter typed, or with a Korean input method on (which reports N as
  // ㅜ or Process) the key's place on the keyboard.
  function letter(e) {
    return /^[a-z]$/i.test(e.key) ? e.key.toLowerCase() : /^Key[A-Z]$/.test(e.code || '') ? e.code.slice(3).toLowerCase() : '';
  }
  function typing(t) {
    return t.isContentEditable || t.tagName === 'TEXTAREA' || t.tagName === 'SELECT' || (t.tagName === 'INPUT' && t.type !== 'checkbox');
  }
  document.addEventListener('keydown', function (e) {
    if (typing(e.target) || e.isComposing || e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.key === 'Escape' && body.classList.contains('toc')) {
      outline(false);
      tocbtn.focus();
      return;
    }
    var k = letter(e);
    if (k === 'n' || k === 'j') step(1);
    else if (k === 'p' || k === 'k') step(-1);
    else return;
    e.preventDefault();
  });
})();
