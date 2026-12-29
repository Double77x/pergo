(function () {
  'use strict';

  var root = document.documentElement;
  var live = document.getElementById('copy-live');
  var modes = ['system', 'light', 'dark'];
  var names = { system: 'System', light: 'Light', dark: 'Dark' };
  var mq = window.matchMedia ? window.matchMedia('(prefers-color-scheme: dark)') : null;
  var scheme = document.getElementById('scheme');
  var schemeButton = document.getElementById('scheme-button');
  var schemeMenu = document.getElementById('scheme-menu');
  var schemeOptions = schemeMenu ? Array.prototype.slice.call(schemeMenu.querySelectorAll('[data-scheme-option]')) : [];
  var themeMeta = document.getElementById('theme-color');

  var pictures = Array.prototype.map.call(document.querySelectorAll('picture[data-shot]'), function (pic) {
    var source = pic.querySelector('source');
    var img = pic.querySelector('img');
    if (!source || !img) return null;
    return { source: source, img: img, light: img.getAttribute('src'), dark: source.getAttribute('srcset') };
  }).filter(Boolean);

  function currentMode() {
    var value = root.getAttribute('data-scheme');
    return value === 'light' || value === 'dark' ? value : 'system';
  }

  /* ── Theme control ──────────────────────────────────────────────── */
  function syncSchemeControl() {
    var mode = currentMode();
    schemeOptions.forEach(function (option) {
      var active = option.getAttribute('data-scheme-option') === mode;
      option.setAttribute('aria-checked', active ? 'true' : 'false');
      option.setAttribute('tabindex', active ? '0' : '-1');
    });
    if (schemeButton) {
      var text = 'Colour scheme: ' + names[mode];
      schemeButton.setAttribute('aria-label', text);
      schemeButton.title = text;
    }
  }

  function applyScheme() {
    var mode = currentMode();
    var resolved = mode === 'dark' || (mode === 'system' && mq && mq.matches) ? 'dark' : 'light';
    root.setAttribute('data-theme', resolved);
    if (themeMeta) themeMeta.setAttribute('content', resolved === 'dark' ? '#08090a' : '#fbfbfb');
    pictures.forEach(function (pic) {
      if (mode === 'system') {
        pic.source.setAttribute('media', '(prefers-color-scheme: dark)');
        pic.img.setAttribute('src', pic.light);
      } else {
        pic.source.setAttribute('media', mode === 'dark' ? 'all' : 'not all');
        pic.img.setAttribute('src', mode === 'dark' ? pic.dark : pic.light);
      }
    });
    syncSchemeControl();
  }

  function closeSchemeMenu(returnFocus) {
    if (!schemeMenu || schemeMenu.hidden) return;
    schemeMenu.hidden = true;
    if (schemeButton) {
      schemeButton.setAttribute('aria-expanded', 'false');
      if (returnFocus) schemeButton.focus();
    }
  }

  function openSchemeMenu() {
    if (!schemeMenu || !schemeButton) return;
    schemeMenu.hidden = false;
    schemeButton.setAttribute('aria-expanded', 'true');
    var active = schemeOptions.filter(function (option) {
      return option.getAttribute('aria-checked') === 'true';
    })[0];
    (active || schemeOptions[0]).focus();
  }

  function chooseScheme(mode) {
    if (modes.indexOf(mode) === -1) return;
    root.setAttribute('data-scheme', mode);
    try {
      localStorage.setItem('pergo-scheme', mode);
    } catch (error) {}
    applyScheme();
    closeSchemeMenu(true);
  }

  if (scheme && schemeButton && schemeMenu && schemeOptions.length) {
    schemeButton.addEventListener('click', function () {
      if (schemeButton.getAttribute('aria-expanded') === 'true') closeSchemeMenu(false);
      else openSchemeMenu();
    });
    schemeButton.addEventListener('keydown', function (event) {
      if (event.key === 'ArrowDown' || event.key === 'ArrowUp') {
        event.preventDefault();
        openSchemeMenu();
      }
    });
    schemeOptions.forEach(function (option) {
      option.addEventListener('click', function () {
        chooseScheme(option.getAttribute('data-scheme-option'));
      });
    });
    schemeMenu.addEventListener('keydown', function (event) {
      var index = schemeOptions.indexOf(document.activeElement);
      if (event.key === 'ArrowDown') {
        event.preventDefault();
        schemeOptions[(index + 1 + schemeOptions.length) % schemeOptions.length].focus();
      } else if (event.key === 'ArrowUp') {
        event.preventDefault();
        schemeOptions[(index - 1 + schemeOptions.length) % schemeOptions.length].focus();
      } else if (event.key === 'Home') {
        event.preventDefault();
        schemeOptions[0].focus();
      } else if (event.key === 'End') {
        event.preventDefault();
        schemeOptions[schemeOptions.length - 1].focus();
      } else if (event.key === 'Escape') {
        event.preventDefault();
        event.stopPropagation();
        closeSchemeMenu(true);
      } else if (event.key === 'Tab') {
        closeSchemeMenu(false);
      }
    });
    document.addEventListener('click', function (event) {
      if (schemeMenu.hidden) return;
      if (!scheme.contains(event.target)) closeSchemeMenu(false);
    });
    document.addEventListener('keydown', function (event) {
      if (event.key === 'Escape' && !schemeMenu.hidden) closeSchemeMenu(true);
    });
  }

  function onSystemChange() {
    if (currentMode() === 'system') applyScheme();
  }
  if (mq) {
    if (mq.addEventListener) mq.addEventListener('change', onSystemChange);
    else if (mq.addListener) mq.addListener(onSystemChange);
  }

  /* ── Copy buttons ───────────────────────────────────────────────── */
  function copyText(text) {
    if (navigator.clipboard && window.isSecureContext) return navigator.clipboard.writeText(text);
    return new Promise(function (resolve, reject) {
      var area = document.createElement('textarea');
      area.value = text;
      area.setAttribute('readonly', '');
      area.style.position = 'fixed';
      area.style.top = '0';
      area.style.left = '0';
      area.style.opacity = '0';
      document.body.appendChild(area);
      area.select();
      try {
        if (document.execCommand('copy')) resolve();
        else reject(new Error('Copy failed'));
      } catch (error) {
        reject(error);
      }
      document.body.removeChild(area);
    });
  }
  Array.prototype.forEach.call(document.querySelectorAll('[data-copy]'), function (copyButton) {
    copyButton.addEventListener('click', function () {
      var holder = copyButton.closest('.code-block') || copyButton.closest('.cmd-row');
      var source = holder ? holder.querySelector('pre code, .cmd-code') : null;
      if (!source) return;
      var text = source.textContent.trim();
      copyText(text).then(function () {
        copyButton.classList.add('copied');
        window.setTimeout(function () { copyButton.classList.remove('copied'); }, 1600);
        if (live) live.textContent = 'Copied: ' + text;
      }).catch(function () {
        if (live) live.textContent = 'Copy failed. Select the text and copy it manually.';
      });
    });
  });

  /* ── FAQ accordion ──────────────────────────────────────────────── */
  Array.prototype.forEach.call(document.querySelectorAll('.faq-item'), function (item) {
    var trigger = item.querySelector('.faq-trigger');
    var panel = item.querySelector('.faq-answer');
    if (!trigger || !panel) return;

    function syncPanel() {
      var open = item.classList.contains('is-open');
      trigger.setAttribute('aria-expanded', open ? 'true' : 'false');
      if (open) panel.removeAttribute('inert');
      else panel.setAttribute('inert', '');
    }

    syncPanel();
    trigger.addEventListener('click', function () {
      item.classList.toggle('is-open');
      syncPanel();
    });
  });

  /* ── Mobile navigation ──────────────────────────────────────────── */
  (function initNav() {
    var toggle = document.getElementById('nav-toggle');
    var nav = document.getElementById('site-nav');
    if (!toggle || !nav) return;

    function setOpen(open) {
      nav.classList.toggle('is-open', open);
      toggle.setAttribute('aria-expanded', open ? 'true' : 'false');
      toggle.setAttribute('aria-label', open ? 'Close menu' : 'Open menu');
    }

    toggle.addEventListener('click', function () {
      setOpen(toggle.getAttribute('aria-expanded') !== 'true');
    });
    nav.addEventListener('click', function (event) {
      if (event.target.closest && event.target.closest('a')) setOpen(false);
    });
    document.addEventListener('keydown', function (event) {
      if (event.key === 'Escape' && nav.classList.contains('is-open')) {
        setOpen(false);
        toggle.focus();
      }
    });
    document.addEventListener('click', function (event) {
      if (!nav.classList.contains('is-open')) return;
      if (!nav.contains(event.target) && !toggle.contains(event.target)) setOpen(false);
    });
    window.addEventListener('resize', function () {
      if (window.innerWidth > 980) setOpen(false);
    });
  })();

  /* ── Active navigation link ─────────────────────────────────────── */
  (function initScrollSpy() {
    var links = Array.prototype.slice.call(document.querySelectorAll('.nav a[href^="#"]'));
    var sections = links.map(function (link) {
      return document.querySelector(link.getAttribute('href'));
    }).filter(Boolean);
    if (!sections.length) return;

    var ticking = false;
    function update() {
      ticking = false;
      var topbar = document.querySelector('.topbar');
      var marker = window.scrollY + (topbar ? topbar.offsetHeight : 68) + 140;
      var current = null;
      sections.forEach(function (section) {
        var rect = section.getBoundingClientRect();
        var top = rect.top + window.scrollY;
        var bottom = rect.bottom + window.scrollY;
        if (top <= marker && bottom > marker) current = '#' + section.id;
      });
      links.forEach(function (link) {
        if (link.getAttribute('href') === current) link.setAttribute('aria-current', 'location');
        else link.removeAttribute('aria-current');
      });
    }
    function onScroll() {
      if (!ticking) {
        ticking = true;
        window.requestAnimationFrame(update);
      }
    }
    window.addEventListener('scroll', onScroll, { passive: true });
    window.addEventListener('resize', onScroll);
    update();
  })();

  /* ── Opening card entrance ──────────────────────────────────────── */
  function initEntrance() {
    if (!root.classList.contains('entrance-pending') || window.__entranceStarted) return;
    window.__entranceStarted = true;
    var cards = Array.prototype.slice.call(document.querySelectorAll('.stage .hero-card'));

    function revealImmediately() {
      if (window.__entranceFallback) {
        window.clearTimeout(window.__entranceFallback);
        window.__entranceFallback = null;
      }
      root.classList.remove('entrance-pending', 'entrance-active');
    }

    function run() {
      if (!root.classList.contains('entrance-pending')) return;
      var vw = window.innerWidth;
      var vh = window.innerHeight;
      var visible = [];
      cards.forEach(function (card, index) {
        var rect = card.getBoundingClientRect();
        if (rect.width > 0 && rect.height > 0 && rect.bottom > 0 && rect.right > 0 && rect.top < vh && rect.left < vw) {
          visible.push({ card: card, index: index, rect: rect });
        }
      });
      if (!visible.length) { revealImmediately(); return; }

      var topMost = Math.min.apply(null, visible.map(function (item) { return item.rect.top; }));
      var singleRow = visible.every(function (item) {
        return Math.abs(item.rect.top - topMost) <= Math.max(4, vh * .04);
      });

      var sorted;
      if (singleRow) {
        sorted = visible.slice().sort(function (a, b) {
          if (a.index === 1) return -1;
          if (b.index === 1) return 1;
          var ca = Math.abs(a.rect.left + a.rect.width / 2 - vw / 2);
          var cb = Math.abs(b.rect.left + b.rect.width / 2 - vw / 2);
          return ca - cb;
        });
      } else {
        sorted = visible.slice().sort(function (a, b) {
          return (a.rect.top - b.rect.top) || (a.rect.left - b.rect.left);
        });
      }

      var compact = vw <= 512;
      var rise = compact ? 11 : 16;
      var easePlace = 'cubic-bezier(.16,1,.3,1)';
      var easeWipe = 'cubic-bezier(.24,.86,.28,1)';
      var animations = [];

      root.classList.add('entrance-active');
      root.classList.remove('entrance-pending');

      function add(el, frames, options) {
        if (!el) return;
        animations.push(el.animate(frames, options));
      }

      try {
        sorted.forEach(function (item, order) {
          var primary = item.index === 1;
          var delay = singleRow ? (primary ? 60 : 245 + (order - 1) * 85) : 70 + order * 115;
          var drift = 0;
          if (singleRow && !primary) {
            var offset = item.rect.left + item.rect.width / 2 - vw / 2;
            var sign = offset === 0 ? 0 : (offset > 0 ? 1 : -1);
            drift = -sign * Math.min(item.rect.width * .018, 7);
          }
          var cardEl = item.card;
          var panel = cardEl.querySelector('.panel');
          var copy = cardEl.querySelector('.card-copy');
          var heading = copy ? copy.querySelector('h2') : null;
          var desc = copy ? copy.querySelector('p') : null;
          var accent = copy ? copy.querySelector('.corner-icon') : null;

          add(cardEl,
            [{ opacity: 0, transform: 'translate3d(' + drift + 'px,' + rise + 'px,0) scale(.985)' }, { opacity: 1, transform: 'none' }],
            { duration: compact ? 780 : (primary ? 960 : 900), delay: delay, easing: easePlace, fill: 'both' });
          add(panel,
            [{ opacity: 0, transform: 'scale(.994)', clipPath: 'inset(0 0 ' + (compact ? 26 : 34) + '% 0)' }, { opacity: 1, transform: 'none', clipPath: 'inset(0 0 0 0)' }],
            { duration: compact ? 620 : 720, delay: delay + 200, easing: easeWipe, fill: 'both' });
          add(copy,
            [{ opacity: 0, transform: 'translate3d(0,' + (compact ? 8 : 11) + 'px,0)' }, { opacity: 1, transform: 'none' }],
            { duration: compact ? 540 : 620, delay: delay + 330, easing: easePlace, fill: 'both' });
          add(heading,
            [{ opacity: 0, clipPath: 'inset(-30% 0 100% 0)' }, { opacity: 1, clipPath: 'inset(-30% 0 -30% 0)' }],
            { duration: compact ? 470 : 540, delay: delay + 350, easing: easeWipe, fill: 'both' });
          add(desc,
            [{ opacity: 0, clipPath: 'inset(-30% 0 100% 0)' }, { opacity: 1, clipPath: 'inset(-30% 0 -30% 0)' }],
            { duration: compact ? 430 : 490, delay: delay + 450, easing: easeWipe, fill: 'both' });
          add(accent,
            [{ opacity: 0, transform: 'scale(.88)' }, { opacity: 1, transform: 'none' }],
            { duration: compact ? 340 : 400, delay: delay + 540, easing: easePlace, fill: 'both' });
        });

        Promise.all(animations.map(function (animation) {
          return animation.finished.catch(function () {});
        })).then(function () {
          animations.forEach(function (animation) { try { animation.cancel(); } catch (error) {} });
          revealImmediately();
        });
      } catch (error) {
        animations.forEach(function (animation) { try { animation.cancel(); } catch (cancelError) {} });
        revealImmediately();
      }
    }

    window.requestAnimationFrame(function () {
      window.requestAnimationFrame(run);
    });
  }

  applyScheme();
  initEntrance();
})();
