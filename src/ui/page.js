// Выполняется на каждой странице до её скриптов.
(() => {
  const CFG = __CFG__;
  const wv = window.chrome && window.chrome.webview;
  if (!wv || !/^https?:$/.test(location.protocol)) return;
  const send = (m) => wv.postMessage(JSON.stringify(m));
  __SOUND__
  if (CFG.sounds) addEventListener('keydown', (e) => qvirqTyped(e, CFG.volume), true);
  // Подсказка браузеру: следующую новую вкладку открыть в фоне.
  addEventListener('mousedown', (e) => {
    if (e.isTrusted && (e.button === 1 || (e.button === 0 && e.ctrlKey)) && e.target.closest?.('a[href]')) send({ t: 'bg' });
  }, true);
  const host = location.hostname.replace(/^www\./, '');
  const blocking = CFG.ads && !CFG.allowed.some((s) => host === s || host.endsWith('.' + s));

  if (blocking && /(^|\.)youtube(-nocookie)?\.com$/.test(location.hostname)) youtube();
  if (window.top !== window) return;
  passwords();
  // Щелчок по половине разделённого экрана: не всякий доходит до движка как смена фокуса.
  addEventListener('pointerdown', (e) => { if (e.isTrusted) send({ t: 'focus' }); }, true);
  if (blocking) cosmetic();

  // Реклама YouTube приходит с того же домена, что и видео, поэтому запросами её не отсечь.
  function youtube() {
    const strip = (o) => {
      if (o && typeof o === 'object') {
        delete o.adPlacements;
        delete o.playerAds;
        delete o.adSlots;
        if (o.playerResponse) strip(o.playerResponse);
      }
      return o;
    };
    const parse = JSON.parse;
    JSON.parse = function (...args) { return strip(parse.apply(this, args)); };
    const json = Response.prototype.json;
    Response.prototype.json = function () { return json.call(this).then(strip); };
    let initial;
    Object.defineProperty(window, 'ytInitialPlayerResponse', {
      configurable: true,
      get: () => initial,
      set: (v) => { initial = strip(v); },
    });
    setInterval(() => {
      document.querySelector('.ytp-ad-skip-button, .ytp-ad-skip-button-modern, .ytp-skip-ad-button')?.click();
      const video = document.querySelector('.ad-showing video');
      if (video && isFinite(video.duration)) video.currentTime = video.duration;
    }, 300);
  }

  // Предлагает сохранить пароль после отправки формы входа.
  function passwords() {
    const capture = () => {
      const pass = [...document.querySelectorAll('input[type=password]')].find((e) => e.value);
      if (!pass) return;
      const inputs = [...(pass.form || document).querySelectorAll('input')];
      const user = inputs.slice(0, inputs.indexOf(pass)).reverse()
        .find((e) => ['text', 'email', 'tel'].includes(e.type) && e.value);
      send({ t: 'login', u: user ? user.value : '', p: pass.value });
    };
    addEventListener('submit', capture, true);
    addEventListener('click', (e) => { if (e.target.closest?.('button, input[type=submit]')) capture(); }, true);
    addEventListener('keydown', (e) => { if (e.key === 'Enter' && e.target.type === 'password') capture(); }, true);
  }

  // Прячет пустые рекламные блоки: сообщает, какие классы и id есть на странице.
  function cosmetic() {
    const seen = new Set();
    let timer = 0;
    const scan = () => {
      timer = 0;
      const classes = [], ids = [];
      for (const el of document.querySelectorAll('[class], [id]')) {
        for (const c of el.classList) if (!seen.has('.' + c)) { seen.add('.' + c); classes.push(c); }
        if (el.id && !seen.has('#' + el.id)) { seen.add('#' + el.id); ids.push(el.id); }
        if (classes.length + ids.length > 3000) break;
      }
      if (classes.length || ids.length) send({ t: 'dom', classes, ids });
    };
    const later = () => { timer ||= setTimeout(scan, 500); };
    addEventListener('DOMContentLoaded', () => {
      send({ t: 'hello' });
      scan();
      new MutationObserver(later).observe(document.documentElement, { childList: true, subtree: true });
    });
  }
})();
