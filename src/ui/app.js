// Интерфейс браузера. Все строки из веба вставляются только как текст.
(() => {
  let sentLook = '', dlActive = 0, dlCount = 0;
  /** Кольцо вокруг кнопки загрузок и отметка о готовом файле. */
  function downloadButton(d) {
    if (!d) return;
    const b = document.getElementById('downloads');
    const replay = (name) => { b.classList.remove(name); void b.offsetWidth; b.classList.add(name); };
    if (d.started > dlCount) replay('started');
    if (dlActive > 0 && d.active === 0 && d.fresh) replay('flash');
    dlActive = d.active; dlCount = d.started;
    b.classList.toggle('busy', d.active > 0);
    b.classList.toggle('unknown', d.active > 0 && d.progress < 0);
    b.classList.toggle('fresh', d.active === 0 && d.fresh);
    b.querySelector('.ring circle + circle').style.strokeDashoffset = 100 - Math.round(Math.max(0, d.progress) * 100);
    b.title = d.active ? `Загрузки: ${d.active}${d.progress >= 0 ? `, ${Math.round(d.progress * 100)}%` : ''}` : 'Загрузки (Ctrl+J)';
  }
  const $ = (id) => document.getElementById(id);
  const send = (cmd, extra = {}) => window.ipc.postMessage(JSON.stringify({ cmd, ...extra }));

  /** h('div.class', {onclick}, дети...) */
  const h = (spec, props, ...children) => {
    const [tag, ...classes] = spec.split('.');
    const el = document.createElement(tag || 'div');
    if (classes.length) el.className = classes.join(' ');
    Object.assign(el, props);
    el.append(...children.flat(Infinity).filter((c) => c !== null && c !== false && c !== undefined));
    return el;
  };
  const icon = (name) => {
    const ns = 'http://www.w3.org/2000/svg';
    const svg = document.createElementNS(ns, 'svg');
    const use = document.createElementNS(ns, 'use');
    use.setAttribute('href', '#i-' + name);
    svg.append(use);
    return svg;
  };
  const host = (url) => { try { return new URL(url).host.replace(/^www\./, ''); } catch { return url; } };
  const plural = (n, one, few, many) => {
    const m = n % 100, k = n % 10;
    return m > 10 && m < 15 ? many : k === 1 ? one : k > 1 && k < 5 ? few : many;
  };

  let state = null;
  const data = { bookmarks: [], history: [], passwords: [], suggestions: null, report: null };
  const shown = new Map(); // раскрытые пароли
  const wanted = { passwords: true, tabs: true, bookmarks: true, history: true, cookies: true };
  let filter = '';
  let importing = false;
  let tabsKey = '', contentKey = '', panelKey = '', barKey = '';

  const THEMES = [
    ['grape', 'Виноград', 315, 1], ['cherry', 'Вишня', 15, 1], ['amber', 'Янтарь', 65, 1], ['forest', 'Лес', 155, 1],
    ['lagoon', 'Лагуна', 205, 1], ['ocean', 'Океан', 255, 1], ['graphite', 'Графит', 260, 0.12],
  ];
  const STYLES = [['gx', 'Срезанные углы'], ['round', 'Закруглённый'], ['soft', 'Мягкий'], ['sharp', 'Прямой']];
  const STORE_ITEM = /^https:\/\/(chromewebstore\.google\.com\/detail|chrome\.google\.com\/webstore\/detail)\/(?:[^/]+\/)?[a-p]{32}/;
  const WALLS = [['none', 'Без обоев'], ['rings', 'Кольца'], ['hills', 'Холмы'], ['dots', 'Точки'], ['dusk', 'Закат'], ['custom', 'Своя']];
  const behind = (url) => send('newTab', { url, background: true });
  const closeMenu = () => document.querySelector('.context')?.remove();

  /** Меню правой кнопки: пункты [название, действие]. */
  function contextMenu(e, items) {
    e.preventDefault();
    closeMenu();
    const menu = h('div.context', { role: 'menu' }, items.map(([label, run]) =>
      h('button', { role: 'menuitem', onclick: () => { closeMenu(); run(); } }, label)));
    document.body.append(menu);
    menu.style.left = Math.min(e.clientX, innerWidth - menu.offsetWidth - 8) + 'px';
    menu.style.top = Math.min(e.clientY, innerHeight - menu.offsetHeight - 8) + 'px';
    menu.firstChild.focus();
  }
  addEventListener('mousedown', (e) => {
    if (!e.target.closest('.context')) closeMenu();
    if (e.button === 1) e.preventDefault(); // без автопрокрутки по средней кнопке
  });
  addEventListener('keydown', (e) => { if (e.key === 'Escape') closeMenu(); });
  addEventListener('blur', closeMenu);
  const set = (key, value) => send('set', { key, value });
  const wallUrl = () => `url("wallpaper?${state.settings.wallpaper_version}")`;

  function applyLook(s) {
    const theme = THEMES.find((t) => t[0] === s.theme);
    const root = document.documentElement;
    root.style.setProperty('--h', theme ? theme[2] : s.hue);
    root.style.setProperty('--k', theme ? theme[3] : 1);
    root.dataset.mode = s.mode;
    root.dataset.style = s.style;
    const look = { h: Number(root.style.getPropertyValue('--h')), k: Number(root.style.getPropertyValue('--k')), mode: s.mode, style: s.style };
    if (JSON.stringify(look) !== sentLook) { sentLook = JSON.stringify(look); send('look', look); }
    downloadButton(state.downloads);
    document.querySelector('[data-side=bookmarks]').hidden = !s.side_bookmarks;
    $('install').hidden = !(state.view === 'page' && STORE_ITEM.test(state.url));
    const bar = s.bookmarks_bar ? 34 : 0;
    root.style.setProperty('--top', 84 + bar + (state.prompt ? 46 : 0) + 'px');
    document.body.classList.toggle('sidebar', s.sidebar && !state.fullscreen);
    const at = state.view === 'page' ? (state.url ? '' : 'page') : state.view;
    document.querySelectorAll('[data-side]').forEach((b) => b.classList.toggle('current', b.dataset.side === at));
    $('bar').hidden = !s.bookmarks_bar;
    $('home').hidden = !s.home_button;
    $('address').placeholder = 'Адрес или поиск в ' + ({ yandex: 'Яндексе', duckduckgo: 'DuckDuckGo', bing: 'Bing' }[s.search] || 'Google');
  }

  /** Значок сайта, а если его нет — первая буква. */
  const mark = (item, spec = 'span.favicon') => {
    const letter = () => h(spec, {}, (host(item.url)[0] || '?').toUpperCase());
    if (!item.icon) return letter();
    const img = h('img.favicon', { src: item.icon, alt: '' });
    img.onerror = () => img.replaceWith(letter());
    return img;
  };


  let dragged = 0;
  function renderTabs() {
    const key = JSON.stringify([state.tabs, state.active]);
    if (key === tabsKey) return;
    tabsKey = key;
    $('tabs').replaceChildren(...state.tabs.map((t, index) => {
      const title = t.title || (t.url ? host(t.url) : 'Новая вкладка');
      let icon_ = t.url ? mark({ url: t.url, icon: t.favicon }) : h('img.favicon', { src: 'logo.svg', alt: '' });
      if (t.loading) icon_ = h('span.favicon.loading');
      const cls = ['li.tab', t.id === state.active && 'active', t.pinned && 'pinned', t.asleep && 'asleep'].filter(Boolean).join('.');
      return h(cls, {
        oncontextmenu: (e) => { e.preventDefault(); send('tabMenu', { id: t.id }); },
        draggable: true,
        ondragstart: (e) => { dragged = t.id; e.dataTransfer.effectAllowed = 'move'; },
        ondragover: (e) => e.preventDefault(),
        ondrop: (e) => { e.preventDefault(); if (dragged && dragged !== t.id) send('move', { id: dragged, to: index }); },
        onauxclick: (e) => { if (e.button === 1) send('close', { id: t.id }); },
      },
      h('button.pick', { title: title + (t.url ? '\n' + t.url : ''), onclick: () => send('select', { id: t.id }) }, icon_, h('span', {}, title)),
      t.audio || t.muted ? h('button.sound', {
        title: t.muted ? 'Включить звук' : 'Выключить звук', ariaLabel: t.muted ? 'Включить звук вкладки' : 'Выключить звук вкладки',
        onclick: () => send('mute', { id: t.id }),
      }, icon(t.muted ? 'mute' : 'sound')) : null,
      h('button.close', { title: 'Закрыть (Ctrl+W)', ariaLabel: 'Закрыть вкладку', onclick: () => send('close', { id: t.id }) }, icon('stop')));
    }));
  }

  function renderBookmarksBar() {
    const key = JSON.stringify([state.bar, state.settings.bar_all]);
    if (key === barKey) return;
    barKey = key;
    $('bar').replaceChildren(
      ...(state.settings.bar_all ? [h('button', { title: 'Все закладки', ariaLabel: 'Все закладки', onclick: () => send('view', { name: 'bookmarks' }) }, icon('grid'))] : []),
      ...state.bar.map((b) => h('button', {
        title: b.title + '\n' + b.url,
        onclick: () => go(b.url),
        onauxclick: (e) => { if (e.button === 1) behind(b.url); },
        oncontextmenu: (e) => { e.preventDefault(); send('bookmarkMenu', { url: b.url }); },
      }, mark(b), h('span', {}, b.title))),
      ...(state.bar.length ? [] : [h('p', {}, 'Нажмите звёздочку в адресной строке, и страница появится здесь.')]));
  }

  let addressTab = 0, addressUrl = null;
  let extKey = '';
  function renderExtensions() {
    const key = JSON.stringify([state.extButtons, state.extOpen]);
    if (key === extKey) return;
    extKey = key;
    $('ext').replaceChildren(...state.extButtons.map((x) => h(x.id === state.extOpen ? 'button.icon.open' : 'button.icon', {
      title: x.name, ariaLabel: x.name,
      onclick: (e) => send('extensionPopup', { id: x.id, right: e.currentTarget.getBoundingClientRect().right }),
    }, x.icon ? h('img', { src: x.icon, alt: '' }) : icon('puzzle'))));
  }

  // Видео создаётся один раз: перерисовка начальной страницы не должна запускать его заново.
  let movie = null;
  function liveWallpaper(s) {
    const src = `https://wall.qvirq/${s.live_file}?${s.wallpaper_version}`;
    if (s.live_file.endsWith('.gif')) return h('img.live', { src, alt: '' });
    if (movie?.getAttribute('src') !== src) {
      movie = h('video.live', { src });
      movie.muted = true;
      movie.loop = true;
    }
    if (!matchMedia('(prefers-reduced-motion: reduce)').matches) queueMicrotask(() => movie.play().catch(() => {}));
    return movie;
  }

  function renderBar() {
    const address = $('address');
    if (state.active !== addressTab || state.url !== addressUrl) {
      addressTab = state.active;
      addressUrl = state.url;
      address.value = state.url;
      clearSuggestions();
    }
    $('back').disabled = !state.back;
    $('forward').disabled = !state.forward;
    $('reload').disabled = !state.url;
    $('reload').firstElementChild.firstElementChild.setAttribute('href', state.loading ? '#i-stop' : '#i-reload');
    $('star').hidden = !state.url;
    $('star').classList.toggle('on', state.bookmarked);
    const s = state.settings;
    const shield = $('shield');
    const off = state.siteAllowed || (!s.block_ads && !s.block_trackers);
    shield.classList.toggle('has', state.blockedCount > 0);
    shield.classList.toggle('off', off);
    $('shield-count').textContent = off ? 'выкл' : state.blockedCount;
    const on = s.vpn !== 'off';
    $('vpn').setAttribute('aria-pressed', on);
    $('vpn').title = on ? (state.vpnStatus || 'VPN включён') : 'VPN выключен. Нажмите, чтобы включить';
    $('prompt').hidden = !state.prompt;
    if (state.prompt) {
      $('prompt-text').textContent = `Сохранить пароль ${state.prompt.username ? 'для ' + state.prompt.username + ' ' : ''}на ${host(state.prompt.origin)}?`;
    }
    document.body.classList.toggle('maximized', state.maximized || state.fullscreen);
    document.querySelector('[data-window=maximize] use').setAttribute('href', state.maximized ? '#i-restore' : '#i-max');
  }

  const toggle = (checked, label, hint, onchange) => h('label.check', {},
    h('input', { type: 'checkbox', checked, onchange: (e) => onchange(e.target.checked) }),
    h('span', {}, label, hint && h('small', {}, hint)));

  function protection() {
    const s = state.settings;
    return [
      h('div.total', {}, String(state.blockedCount)),
      h('p', {}, `${plural(state.blockedCount, 'запрос заблокирован', 'запроса заблокировано', 'запросов заблокировано')} на этой странице. За всё время: ${state.blockedTotal}.`),
      toggle(s.block_ads, 'Блокировать рекламу', null, (v) => set('block_ads', v)),
      toggle(s.block_trackers, 'Блокировать трекеры', null, (v) => set('block_trackers', v)),
      state.site && toggle(!state.siteAllowed, `Защищать ${state.site}`, 'Отключите, если сайт работает неправильно', () => send('toggleSite')),
      state.blocked.length ? h('h2', {}, 'Кого не пустили') : null,
      h('ul.domains', {}, state.blocked.map((b) => h('li', {},
        h('span', { title: b.host }, b.host), h('small', {}, b.tracker ? 'трекер' : 'реклама'), h('span', {}, String(b.count))))),
    ];
  }

  function menu() {
    const item = (label, keys, onclick) => h('button.item', { onclick }, h('span', {}, label), h('small', {}, keys));
    const view = (name) => () => { send('panel', { name: 'menu' }); send('view', { name }); };
    const key = (name) => () => send('key', { name });
    return [h('div.menu', {},
      item('Новая вкладка', 'Ctrl+T', key('new')),
      item('Открыть закрытую вкладку', 'Ctrl+Shift+T', key('reopen')),
      h('hr'),
      item('Закладки', '', view('bookmarks')),
      item('История', 'Ctrl+H', view('history')),
      item('Загрузки', 'Ctrl+J', () => send('downloads')),
      h('hr'),
      h('div.zoom', {}, h('span', {}, 'Масштаб'),
        h('button.plain', { ariaLabel: 'Уменьшить', onclick: () => send('zoom', { delta: -10 }) }, '−'),
        h('button.plain', { title: 'Вернуть 100%', onclick: () => send('zoom', { delta: 0 }) }, state.settings.zoom + '%'),
        h('button.plain', { ariaLabel: 'Увеличить', onclick: () => send('zoom', { delta: 10 }) }, '+')),
      item('Во весь экран', 'F11', key('fullscreen')),
      item('Печать', 'Ctrl+P', () => send('print')),
      h('hr'),
      item('Настройки', '', view('settings')),
      item('Выход', '', () => send('window', { action: 'close' }))),
    h('p', {}, 'Поиск по странице: Ctrl+F. Инструменты разработчика: F12.')];
  }

  function chooseWallpaper(file) {
    const image = new Image();
    image.onload = () => {
      // Уменьшаем, чтобы большой снимок не тормозил стартовую страницу.
      const k = Math.min(1, 2560 / image.width);
      const canvas = h('canvas', { width: Math.round(image.width * k), height: Math.round(image.height * k) });
      canvas.getContext('2d').drawImage(image, 0, 0, canvas.width, canvas.height);
      URL.revokeObjectURL(image.src);
      send('wallpaper', { data: canvas.toDataURL('image/jpeg', 0.88) });
    };
    image.onerror = () => App.toast('Этот файл не открывается как картинка');
    image.src = URL.createObjectURL(file);
  }

  function customize() {
    const s = state.settings;
    const swatch = (id, name, hue, k) => {
      const el = h(s.theme === id ? 'button.swatch.on' : 'button.swatch', { onclick: () => set('theme', id) }, h('i'), name);
      el.firstChild.style.setProperty('--h', hue);
      el.firstChild.style.setProperty('--k', k);
      return el;
    };
    const file = h('input', { type: 'file', accept: 'image/*', hidden: true, onchange: (e) => e.target.files[0] && chooseWallpaper(e.target.files[0]) });
    return [
      h('button.primary', { style: 'width:100%', onclick: () => { send('panel', { name: 'customize' }); send('view', { name: 'settings' }); } }, 'Все настройки'),
      h('h2', {}, 'Цветовая тема'),
      h('div.swatches', {}, THEMES.map((t) => swatch(...t)), swatch('custom', 'Свой', s.hue, 1)),
      h('h3', {}, 'Свой цвет'),
      h('input.hue', {
        type: 'range', min: 0, max: 359, value: s.hue, ariaLabel: 'Оттенок',
        oninput: (e) => document.documentElement.style.setProperty('--h', e.target.value),
        onchange: (e) => { set('hue', Number(e.target.value)); set('theme', 'custom'); },
      }),
      h('h3', {}, 'Светлая или тёмная'),
      h('div.segment', {}, [['system', 'Как в Windows'], ['light', 'Светлая'], ['dark', 'Тёмная']].map(([v, label]) =>
        h(s.mode === v ? 'button.on' : 'button', { onclick: () => set('mode', v) }, label))),
      h('h2', {}, 'Стиль окна'),
      h('div.styles', {}, STYLES.map(([v, label]) => h(s.style === v ? 'button.on' : 'button', { onclick: () => set('style', v) }, label))),
      h('h2', {}, 'Обои начальной страницы'),
      h('div.walls', {}, WALLS.map(([id, label]) => {
        const preview = h('span.wp-' + id);
        if (id === 'custom' && s.wallpaper_version) preview.style.backgroundImage = wallUrl();
        return h(s.wallpaper === id || (id === 'custom' && s.wallpaper === 'live') ? 'button.wall.on' : 'button.wall', {
          onclick: () => (id === 'custom' && !s.wallpaper_version ? send('pickWallpaper') : set('wallpaper', id)),
        }, preview, h('b', {}, label));
      })),
      h('div.line', {},
        h('button.plain', { onclick: () => send('pickWallpaper') }, 'Картинка или видео'),
        h('button.plain', { onclick: () => send('pickWallpaperFolder') }, s.wallpaper_dir ? 'Другая папка' : 'Из папки')),
      s.wallpaper_dir ? h('p', {}, s.wallpaper_dir) : null,
      h('div.walls', {}, state.pictures.map((name, index) => h('button.wall', { title: name, ariaLabel: name, onclick: () => send('folderWallpaper', { index }) },
        /\.(mp4|webm)$/i.test(name) ? h('b', {}, '▶ ' + name)
          : h('img', { src: `picture?${index}&${encodeURIComponent(s.wallpaper_dir)}`, alt: '', loading: 'lazy' })))),
      h('h2', {}, 'Что показывать'),
      toggle(s.show_shortcuts, 'Ярлыки на начальной странице', null, (v) => set('show_shortcuts', v)),
      toggle(s.bookmarks_bar, 'Панель закладок', 'Ctrl+Shift+B', (v) => set('bookmarks_bar', v)),
      toggle(s.home_button, 'Кнопка «Домой»', null, (v) => set('home_button', v)),
      toggle(s.sidebar, 'Боковая панель', null, (v) => set('sidebar', v)),
      toggle(s.side_bookmarks, 'Кнопка закладок на боковой панели', null, (v) => set('side_bookmarks', v)),
      toggle(s.bar_all, 'Кнопка «Все закладки» на панели закладок', null, (v) => set('bar_all', v)),
    ];
  }

  function renderPanel() {
    const name = state.panel;
    $('panel').hidden = !name;
    document.body.classList.toggle('side', !!name);
    const s = state.settings;
    const key = JSON.stringify([name, s, name === 'customize' && state.pictures, name === 'shield' && [state.blocked, state.blockedCount, state.siteAllowed, state.site, state.blockedTotal]]);
    if (key === panelKey) return;
    const scroll = panelKey.startsWith(`["${name}"`) ? $('panel').scrollTop : 0;
    panelKey = key;
    const parts = name === 'shield' ? protection() : name === 'menu' ? menu() : name === 'customize' ? customize() : [];
    $('panel').replaceChildren(...parts.filter(Boolean));
    $('panel').scrollTop = scroll;
  }

  const COLORS = [['', 'Авто'], ['white', 'Белый'], ['black', 'Чёрный'], ['25', 'Красный'], ['60', 'Оранжевый'], ['150', 'Зелёный'], ['220', 'Голубой'], ['262', 'Синий'], ['305', 'Фиолетовый']];

  /** Красит карточку: выбранным цветом или постоянным для этого адреса. */
  function paint(el, color, url) {
    if (color === 'white' || color === 'black') {
      el.classList.add(color);
      return el;
    }
    let hue = Number(color);
    if (color === '') hue = [...host(url)].reduce((n, c) => (n * 31 + c.charCodeAt(0)) % 360, 7);
    el.style.setProperty('--card', hue);
    return el;
  }

  /** Перетаскивание карточки мышью: она идёт за курсором и встаёт на место той, над которой отпущена. */
  function draggable(tile, index) {
    tile.dataset.index = index;
    tile.addEventListener('pointerdown', (down) => {
      if (down.button !== 0 || down.target.closest('.edit')) return;
      let moved = false, over = null;
      const move = (e) => {
        const x = e.clientX - down.clientX, y = e.clientY - down.clientY;
        if (!moved && Math.hypot(x, y) < 6) return;
        if (!moved) { moved = true; tile.classList.add('dragging'); tile.setPointerCapture(down.pointerId); }
        tile.style.translate = `${x}px ${y}px`;
        const next = document.elementsFromPoint(e.clientX, e.clientY)
          .map((el) => el.closest?.('.tile[data-index]')).find((t) => t && t !== tile) || null;
        over?.classList.remove('target');
        over = next;
        over?.classList.add('target');
      };
      const end = (e) => {
        removeEventListener('pointermove', move);
        removeEventListener('pointerup', end);
        removeEventListener('pointercancel', end);
        if (!moved) return;
        // Щелчок после перетаскивания не должен открывать сайт.
        const swallow = (c) => { c.stopPropagation(); c.preventDefault(); };
        addEventListener('click', swallow, true);
        setTimeout(() => removeEventListener('click', swallow, true), 0);
        tile.classList.remove('dragging');
        tile.style.translate = '';
        over?.classList.remove('target');
        if (over && e.type === 'pointerup') send('moveShortcut', { from: index, to: Number(over.dataset.index) });
      };
      addEventListener('pointermove', move);
      addEventListener('pointerup', end);
      addEventListener('pointercancel', end);
    });
    return tile;
  }

  /** Открытые сайты, которых ещё нет среди карточек. */
  function openSites() {
    const taken = new Set(state.shortcuts.map((s) => s.url));
    return state.tabs.filter((t) => /^https?:/.test(t.url) && !taken.has(t.url) && taken.add(t.url));
  }

  function editShortcut(index) {
    const old = index === undefined ? { title: '', url: '', color: '' } : state.shortcuts[index];
    const title = h('input.text', { value: old.title, placeholder: 'Если пусто, будет адрес сайта' });
    const url = h('input.text', { value: old.url, required: true, placeholder: 'example.com' });
    let color = old.color;
    const colors = h('div.colors', {}, COLORS.map(([value, name]) => {
      const dot = h(value === color ? 'button.dot.on' : 'button.dot', {
        type: 'button', title: name, ariaLabel: name,
        onclick: () => {
          color = value;
          colors.querySelectorAll('.dot').forEach((d) => d.classList.toggle('on', d === dot));
        },
      }, value === '' ? 'А' : '');
      return value === '' ? dot : paint(dot, value, '');
    }));
    const dialog = $('dialog');
    const form = h('form', {
      onsubmit: (e) => {
        e.preventDefault();
        send('addShortcut', { title: title.value, url: url.value, index: index ?? null, color });
        dialog.close();
      },
    },
    h('h2', { style: 'margin-top:0' }, index === undefined ? 'Новый ярлык' : 'Ярлык'),
    index === undefined && openSites().length ? [
      h('label', {}, 'Открытые вкладки'),
      h('div.suggest', {}, openSites().map((t) => h('button', {
        type: 'button', title: t.url,
        onclick: () => { send('addShortcut', { title: '', url: t.url, index: null, color }); dialog.close(); },
      }, mark({ url: t.url, icon: t.favicon }), h('span', {}, t.title || host(t.url)), h('small', {}, host(t.url))))),
      h('p', {}, 'Или введите адрес:'),
    ] : null,
    h('label', {}, 'Название', title),
    h('label', {}, 'Адрес', url),
    h('label', {}, 'Цвет карточки'),
    colors,
    h('div.line', {},
      index === undefined ? null : h('button.plain.left', { type: 'button', onclick: () => { send('removeShortcut', { index }); dialog.close(); } }, 'Удалить'),
      h('button.plain', { type: 'button', onclick: () => dialog.close() }, 'Отмена'),
      h('button.primary', {}, 'Сохранить')));
    dialog.replaceChildren(form);
    dialog.showModal();
  }

  function card(b, index) {
    // Длинные заголовки страниц из закладок на карточке не читаются — вместо них адрес.
    const name = b.title.length > 18 ? host(b.url) : b.title;
    const size = name.length > 14 ? 16 : name.length > 9 ? 19 : 23;
    const face = paint(h('button.face', {
      title: b.title + '\n' + b.url,
      onclick: (e) => (e.ctrlKey ? behind(b.url) : go(b.url)),
      onauxclick: (e) => { if (e.button === 1) behind(b.url); },
      oncontextmenu: (e) => contextMenu(e, [
        ['Открыть', () => go(b.url)],
        ['Открыть в новой вкладке', () => send('newTab', { url: b.url })],
        ['Открыть в фоновой вкладке', () => behind(b.url)],
        ['Копировать адрес', () => navigator.clipboard.writeText(b.url).then(() => App.toast('Адрес скопирован'))],
        ['Изменить', () => editShortcut(index)],
        ['Удалить', () => send('removeShortcut', { index })],
      ]),
    },
      b.icon ? mark(b, 'span') : null,
      h('span.label', { style: `font-size:${size}px` }, name)), b.color, b.url);
    face.querySelectorAll('img').forEach((i) => { i.draggable = false; });
    return draggable(h('div.tile', {}, face,
      h('button.edit', { ariaLabel: 'Изменить ярлык', title: 'Изменить', onclick: () => editShortcut(index) }, icon('pen'))), index);
  }

  function startPage() {
    const s = state.settings;
    const tiles = h('div.tiles', {},
      state.shortcuts.map(card),
      h('div.tile', {}, h('button.face.add', { title: 'Добавить ярлык', ariaLabel: 'Добавить ярлык', onclick: () => editShortcut() }, icon('plus'))));
    const page = h('div.start.wp-' + s.wallpaper, {},
      s.wallpaper === 'live' ? liveWallpaper(s) : null,
      s.show_shortcuts ? tiles : null);
    if (s.wallpaper === 'custom') page.style.backgroundImage = wallUrl();
    return page;
  }

  const sheet = (title, ...children) => h('div.sheet', {}, h('h1', {}, title), ...children);

  function listPage(title, items, empty, row) {
    const list = h('ul.rows');
    const fill = () => {
      const q = filter.toLowerCase();
      const found = items.filter((i) => !q || JSON.stringify(i).toLowerCase().includes(q)).slice(0, 300);
      list.replaceChildren(...found.map(row));
      if (!found.length) list.append(h('p', {}, items.length ? 'Ничего не найдено.' : empty));
    };
    fill();
    return sheet(title, h('input.search', { placeholder: 'Поиск', value: filter, oninput: (e) => { filter = e.target.value; fill(); } }), list);
  }

  const linkRow = (item, sub, ...actions) => h('li.row', {},
    h('button.main', { onclick: () => send('go', { input: item.url }) }, h('div', {}, item.title || item.url), h('small', {}, sub)),
    ...actions);

  /** Окно с паролем для файла копии. */
  function askPassword(create) {
    const dialog = $('dialog');
    const field = () => h('input.text', { type: 'password', required: true, minLength: create ? 8 : 1, autocomplete: 'off' });
    const first = field(), second = create ? field() : null;
    const wrong = h('p', { role: 'alert' });
    dialog.replaceChildren(h('form', {
      onsubmit: (e) => {
        e.preventDefault();
        if (second && second.value !== first.value) { wrong.textContent = 'Пароли не совпадают'; return; }
        send(create ? 'backupExport' : 'backupImport', { password: first.value });
        dialog.close();
        dialog.replaceChildren();
      },
    },
    h('h2', { style: 'margin-top:0' }, create ? 'Пароль для копии' : 'Открыть копию'),
    h('p', {}, create ? 'Не короче 8 символов. Без него файл не открыть: восстановить пароль нельзя.' : 'Введите пароль, заданный при сохранении.'),
    h('label', {}, 'Пароль', first),
    second && h('label', {}, 'Ещё раз', second),
    wrong,
    h('div.line', {}, h('button.plain', { type: 'button', onclick: () => dialog.close() }, 'Отмена'), h('button.primary', {}, create ? 'Дальше' : 'Выбрать файл'))));
    dialog.showModal();
  }

  const pages = {
    bookmarks: () => listPage('Закладки', data.bookmarks,
      'Закладок пока нет. Нажмите Ctrl+D на нужной странице или перенесите их из Opera GX.',
      (b) => linkRow(b, [b.folder, host(b.url)].filter(Boolean).join(', '),
        h('button', { onclick: () => send('removeBookmark', { url: b.url }) }, 'Удалить'))),

    history: () => {
      const page = listPage('История', data.history, 'История пуста.',
        (v) => linkRow(v, `${host(v.url)}, ${new Date(v.at * 1000).toLocaleString('ru', { day: 'numeric', month: 'long', hour: '2-digit', minute: '2-digit' })}`));
      if (data.history.length) {
        let armed = false;
        page.append(h('p', {}, ''), h('button.plain', {
          onclick: (e) => { if (armed) send('clearHistory'); else { armed = true; e.target.textContent = 'Нажмите ещё раз, чтобы удалить всю историю'; } },
        }, 'Очистить историю'));
      }
      return page;
    },

    passwords: () => listPage('Пароли', data.passwords,
      'Паролей пока нет. Перенесите их из Opera GX или сохраните при следующем входе на сайт.',
      (p) => {
        let armed = false;
        return h('li.row', {},
          h('div.main', {}, h('div', {}, host(p.origin)), h('small', {}, (p.username || 'без логина') + (shown.has(p.index) ? '   ' + shown.get(p.index) : ''))),
          h('button', {
            onclick: () => { if (shown.delete(p.index)) rerender(); else send('reveal', { index: p.index, copy: false }); },
          }, shown.has(p.index) ? 'Скрыть' : 'Показать'),
          h('button', { onclick: () => send('reveal', { index: p.index, copy: true }) }, 'Копировать'),
          h('button', {
            onclick: (e) => {
              if (armed) { shown.clear(); send('deleteLogin', { index: p.index }); } else { armed = true; e.target.textContent = 'Точно удалить?'; }
            },
          }, 'Удалить'));
      }),

    import: () => {
      const option = (key, label, hint) => toggle(wanted[key], label, hint, (v) => { wanted[key] = v; });
      const r = data.report;
      return sheet('Перенос из Opera GX',
        !state.operaFound
          ? h('p', {}, 'Профиль Opera GX на этом компьютере не найден.')
          : [
            h('p', {}, 'Сначала полностью закройте Opera GX (меню, затем «Выход»), иначе она не отдаст вкладки и входы на сайтах. Всё копируется только внутри этого компьютера, в самой Opera ничего не меняется.'),
            option('passwords', 'Пароли', 'Хранятся зашифрованными под вашей учётной записью Windows'),
            option('tabs', 'Открытые вкладки', 'Загрузятся, только когда вы их откроете'),
            option('bookmarks', 'Закладки'),
            option('history', 'История'),
            option('cookies', 'Входы на сайтах (cookie)', 'Чтобы не входить заново. Часть сайтов всё равно может попросить пароль'),
            h('p', {}, ''),
            h('button.primary', {
              disabled: importing,
              onclick: () => { importing = true; data.report = null; send('import', { wanted }); rerender(); },
            }, importing ? 'Переношу' : 'Перенести'),
            r && h('div.report', {},
              h('div', {}, `Перенесено: паролей ${r.passwords}, вкладок ${r.tabs}, закладок ${r.bookmarks}, записей истории ${r.history}, cookie ${r.cookies}.`),
              r.problems.length ? h('ul', {}, r.problems.map((p) => h('li', {}, p))) : null),
          ],
        h('h2', {}, 'Что не переносится'),
        h('p', {}, 'Расширения, темы, GX Control и локальные данные сайтов. Расширения для блокировки рекламы здесь не нужны.'));
    },

    settings: () => {
      const s = state.settings;
      const options = (value, list, onchange) => h('select', { onchange: (e) => onchange(e.target.value) },
        list.map(([v, label]) => h('option', { value: v, selected: String(v) === String(value) }, label)));
      const field = (label, control) => h('div.field', {}, h('span', {}, label), control);
      const pick = (label, key, list, map = (v) => v) => field(label, options(s[key], list, (v) => set(key, map(v))));
      const flag = (key, label, hint) => toggle(s[key], label, hint, (v) => set(key, v));
      const button = (label, onclick) => h('button.plain', { onclick }, label);
      const saved = (key, placeholder) => {
        const input = h('input.text', { value: s[key], placeholder, spellcheck: false, style: 'flex:1' });
        return h('div.line', {}, input, button('Сохранить', () => set(key, input.value)));
      };
      const clear = { history: true, cookies: false, cache: true };
      const ask = [['ask', 'Спрашивать'], ['allow', 'Разрешать'], ['block', 'Запрещать']];
      const restart = 'Вступит в силу после перезапуска браузера';

      const source = h('input.text', { placeholder: 'Ссылка из Chrome Web Store', spellcheck: false, style: 'flex:1' });
      const extensions = ['Расширения', [
        h('p', {}, 'Откройте расширение в Chrome Web Store и нажмите «Установить расширение» в адресной строке, или вставьте ссылку сюда. Значки включённых расширений появляются в панели. Работают не все расширения.'),
        h('div.line', {}, source, button('Установить', () => send('extensionInstall', { source: source.value }))),
        h('div.line', {},
          button('Открыть магазин', () => send('newTab', { url: 'https://chromewebstore.google.com/' })),
          button('Из файла .crx или .zip', () => send('extensionFile')),
          button('Из папки', () => send('extensionFolder'))),
        h('ul.rows', {}, state.extensions.map((x) => h('li.row', {},
          h('div.main', {}, h('div', {}, x.name), h('small', {}, x.enabled ? 'Включено' : 'Выключено')),
          x.page && x.enabled ? h('button', { onclick: () => send('extensionOpen', { id: x.id }) }, 'Открыть') : null,
          h('button', { onclick: () => send('extensionToggle', { id: x.id, on: !x.enabled }) }, x.enabled ? 'Выключить' : 'Включить'),
          h('button', { onclick: () => send('extensionRemove', { id: x.id }) }, 'Удалить')))),
      ]];
      const sounds = ['Звуки', [
        flag('key_sounds', 'Звуки печати', 'На сайтах, открытых до изменения, заработает после обновления страницы'),
        field('Громкость', h('input', { type: 'range', min: 5, max: 100, step: 5, value: s.key_volume, ariaLabel: 'Громкость', style: 'width:220px',
          onchange: (e) => { set('key_volume', Number(e.target.value)); qvirqKeys('a', Number(e.target.value)); } })),
      ]];
      const basic = [
        ['Блокировка рекламы', [
          flag('block_ads', 'Блокировать рекламу', 'EasyList, RU AdList, uBlock, список Peter Lowe'),
          flag('block_trackers', 'Блокировать трекеры', 'EasyPrivacy и фильтры приватности uBlock'),
          h('div.line', {}, button('Обновить списки', () => send('updateLists')), h('span.note', {}, state.lists)),
          s.allowed_sites.length ? h('h3', {}, 'Сайты без блокировки') : null,
          h('ul.rows', {}, s.allowed_sites.map((site) => h('li.row', {},
            h('div.main', {}, site), h('button', { onclick: () => set('remove_allowed', site) }, 'Вернуть защиту')))),
        ]],
        ['VPN', (() => {
          const custom = h('input.text', { value: s.vpn_custom, placeholder: 'socks5://логин:пароль@сервер:порт', spellcheck: false, style: 'flex:1' });
          return [
            h('p', {}, 'Кнопка VPN направляет трафик браузера через выбранный сервер. Если он недоступен, страницы не открываются: напрямую ничего не уходит.'),
            field('Через что подключаться', options(s.vpn_preferred, [['warp', 'Cloudflare WARP'], ['custom', 'Свой сервер']], (v) => set('vpn_preferred', v))),
            h('div.line', {}, button('Проверить адрес', () => send('vpnCheck')), h('span.note', {}, state.vpnStatus)),
            s.vpn_preferred === 'warp'
              ? [h('p', {}, 'Кнопка VPN сама подключает установленный WARP. Если его ещё нет, установите программу, затем один раз выполните в PowerShell:'),
                h('p', {}, h('code', {}, 'warp-cli registration new; warp-cli mode proxy; warp-cli connect')),
                button('Открыть страницу загрузки', () => send('download', { what: 'warp' }))]
              : h('div.line', {}, custom, button('Сохранить', () => set('vpn_custom', custom.value))),
          ];
        })()],
        ['Внешний вид', [
          field('Цвета и обои', button('Оформление', () => send('panel', { name: 'customize' }))),
          pick('Масштаб страниц', 'zoom', [50, 67, 75, 80, 90, 100, 110, 125, 150, 175, 200, 250].map((z) => [z, z + '%']), Number),
          flag('bookmarks_bar', 'Панель закладок', 'Ctrl+Shift+B'),
          flag('sidebar', 'Боковая панель'),
          flag('side_bookmarks', 'Кнопка закладок на боковой панели'),
          flag('bar_all', 'Кнопка «Все закладки» на панели закладок'),
          pick('Стиль окна', 'style', STYLES),
          flag('show_shortcuts', 'Ярлыки на начальной странице'),
        ]],
        ['Браузер по умолчанию', [
          field('Открывать ссылки из других программ в Qvirq', button('Сделать по умолчанию', () => send('defaultBrowser'))),
        ]],
        ['При запуске', [
          pick('При запуске открывать', 'startup', [['restore', 'Прошлые вкладки'], ['newtab', 'Новую вкладку'], ['home', 'Домашнюю страницу']]),
          h('h3', {}, 'Домашняя страница'),
          saved('home_page', 'example.com'),
          flag('home_button', 'Показывать кнопку «Домой»'),
        ]],
        ['Поисковая система', [
          pick('Поиск в адресной строке', 'search', [['google', 'Google'], ['yandex', 'Яндекс'], ['bing', 'Bing'], ['duckduckgo', 'DuckDuckGo']]),
        ]],
        sounds,
        extensions,
      ];
      const advanced = [
        ['Конфиденциальность и защита', [
          pick('Защита от слежки движка', 'tracking', [['off', 'Выключена'], ['basic', 'Основная'], ['balanced', 'Сбалансированная'], ['strict', 'Строгая']]),
          flag('smartscreen', 'Предупреждать об опасных сайтах и файлах', 'Microsoft SmartScreen проверяет адреса на серверах Microsoft'),
          flag('do_not_track', 'Просить сайты не отслеживать', 'Отправляет Do Not Track и Global Privacy Control; сайты могут их не учитывать'),
          flag('javascript', 'Разрешить JavaScript', 'Без него многие сайты не работают'),
          h('h3', {}, 'Очистить данные'),
          toggle(clear.history, 'История посещений', null, (v) => { clear.history = v; }),
          toggle(clear.cookies, 'Cookie и данные сайтов', 'Придётся заново входить на сайты', (v) => { clear.cookies = v; }),
          toggle(clear.cache, 'Кэш', null, (v) => { clear.cache = v; }),
          h('div.line', {}, button('Очистить выбранное', () => send('clearData', clear))),
          flag('clear_on_start', 'Очищать историю и cookie при каждом запуске'),
        ]],
        ['Разрешения сайтов', [
          pick('Камера', 'camera', ask), pick('Микрофон', 'microphone', ask),
          pick('Местоположение', 'location', ask), pick('Уведомления', 'notifications', ask),
          h('p', {}, 'Всплывающие окна без вашего клика движок блокирует всегда.'),
        ]],
        ['Пароли и автозаполнение', [
          flag('offer_passwords', 'Предлагать сохранять пароли'),
          flag('autofill_passwords', 'Подставлять сохранённые пароли'),
          flag('form_autofill', 'Подсказывать имя, адрес и другие поля форм'),
          field('Сохранённых паролей: ' + state.counts.passwords, button('Открыть список', () => send('view', { name: 'passwords' }))),
          field('Пароли, вкладки и закладки из Opera GX', button('Перенести', () => send('view', { name: 'import' }))),
        ]],
        ['Резервная копия', [
          h('p', {}, 'Пароли, закладки и ярлыки в одном файле под вашим паролем. Пригодится после переустановки Windows.'),
          h('div.line', {}, button('Сохранить в файл', () => askPassword(true)), button('Восстановить из файла', () => askPassword(false))),
        ]],
        ['Загрузки', [
          field(h('span', {}, 'Папка: ', h('code', {}, s.download_dir || 'как в Windows («Загрузки»)')), button('Выбрать', () => send('pickDownloadDir'))),
          flag('ask_download', 'Спрашивать, куда сохранить каждый файл'),
        ]],
        ['Система', [
          pick('Усыплять вкладки, которые не открывали', 'sleep_minutes', [[0, 'Никогда'], [5, '5 минут'], [15, '15 минут'], [30, '30 минут'], [60, 'Час']], Number),
          flag('hardware_acceleration', 'Использовать аппаратное ускорение', restart),
          field('Вернуть настройки к начальным', button('Сбросить', () => send('resetSettings'))),
          h('p', {}, 'Пароли, закладки, история и ярлыки при сбросе остаются.'),
        ]],
        ['О браузере', [
          h('div.line', {}, h('img', { src: 'logo.svg', width: 40, height: 40, alt: '' }), h('span', {}, `Qvirq ${state.version}`)),
          h('p', {}, `Движок Chromium (Microsoft Edge WebView2) ${data.engine || ''}. Обновляется вместе с Windows.`),
          h('h3', {}, 'Новые версии Qvirq'),
          h('p', {}, 'Репозиторий на GitHub, где выходят выпуски. Пока поле пустое, проверки нет.'),
          saved('update_repo', 'владелец/название'),
          h('div.line', {},
            button('Проверить сейчас', () => send('checkUpdate')),
            state.update.available ? button('Открыть страницу выпуска', () => send('openUpdate')) : null,
            h('span.note', {}, state.update.status)),
        ]],
      ];
      const sections = [...basic, ...advanced];
      const titles = sections.map(([title]) => h('h2', {}, title));
      const cards = sections.map(([, rows]) => h('div.card', {}, rows));
      // Поиск по настройкам прячет разделы, в которых нет нужного слова.
      const find = () => {
        const q = filter.trim().toLowerCase();
        sections.forEach(([title], i) => {
          const hit = !q || (title + ' ' + cards[i].textContent).toLowerCase().includes(q);
          titles[i].hidden = cards[i].hidden = !hit;
        });
      };
      const nav = (label, index, sub) => h(sub ? 'button.sub' : 'button', {
        onclick: (e) => {
          e.currentTarget.parentElement.querySelectorAll('button').forEach((b) => b.classList.toggle('on', b === e.currentTarget));
          titles[index].scrollIntoView({ behavior: 'smooth' });
        },
      }, label);
      find();
      return h('div.settings', {},
        h('nav', {}, h('strong', {}, 'Настройки'),
          nav('Основные', 0),
          nav('Расширенные', basic.length),
          advanced.map(([title], i) => nav(title, basic.length + i, true))),
        h('div.body', {},
          h('input.search', { placeholder: 'Поиск в настройках', value: filter, oninput: (e) => { filter = e.target.value; find(); } }),
          sections.map((_, i) => [titles[i], cards[i]])));
    },
  };

  function contentName() {
    if (data.suggestions) return 'suggest';
    if (state.view !== 'page') return state.view;
    return state.url ? null : 'start';
  }

  function renderContent(force) {
    const name = contentName();
    // Перерисовываем только когда изменилось то, что страница показывает, чтобы не сбивать ввод.
    const key = JSON.stringify([name,
      name === 'settings' && [state.settings, state.update, state.lists, state.vpnStatus, state.counts.passwords, state.extensions],
      name === 'start' && [state.settings, state.shortcuts, state.counts.bookmarks > 0]]);
    if (!force && key === contentKey) return;
    const same = contentKey.startsWith(`["${name}"`);
    if (!same) filter = '';
    contentKey = key;
    if (!name) { $('content').replaceChildren(); return; }
    if (name === 'suggest') {
      $('content').replaceChildren(h('div.sheet', {}, h('ul.rows', {}, data.suggestions.map((s, i) => h('li.row', {},
        h('button.main', { id: 's' + i, onmousedown: (e) => e.preventDefault(), onclick: () => go(s.url) },
          h('div', {}, s.title || s.url), h('small', {}, `${s.from}: ${s.url}`)))))));
      return;
    }
    const scroll = same ? $('content').scrollTop : 0;
    const page = name === 'start' ? startPage() : pages[name]?.();
    $('content').replaceChildren(page || '');
    $('content').scrollTop = scroll;
  }
  const rerender = () => renderContent(true);

  function go(input) {
    clearSuggestions();
    $('address').blur();
    send('go', { input });
  }

  let picked = -1;
  function clearSuggestions() {
    picked = -1;
    if (!data.suggestions) return;
    data.suggestions = null;
    send('overlay', { on: false });
    if (state) renderContent(true);
  }

  /** Список открытых вкладок с поиском; страница на это время убирается из-под окна. */
  function searchTabs() {
    const dialog = $('dialog');
    if (dialog.open) return;
    let found = [], at = 0;
    const list = h('ul.rows.found');
    const choose = (t) => { dialog.close(); send('select', { id: t.id }); };
    const mark_ = () => [...list.children].forEach((li, i) => li.classList.toggle('on', i === at));
    const fill = (q) => {
      found = state.tabs.filter((t) => (t.title + ' ' + t.url).toLowerCase().includes(q.trim().toLowerCase())).slice(0, 100);
      at = 0;
      list.replaceChildren(...found.map((t) => h('li.row', {},
        h('button.main', { type: 'button', onclick: () => choose(t) }, h('div', {}, t.title || (t.url ? host(t.url) : 'Новая вкладка')), h('small', {}, t.url)),
        h('button', { type: 'button', ariaLabel: 'Закрыть вкладку', title: 'Закрыть', onclick: (e) => { send('close', { id: t.id }); e.currentTarget.parentElement.remove(); } }, icon('stop')))));
      if (!found.length) list.append(h('p', {}, 'Ничего не найдено.'));
      mark_();
    };
    const input = h('input.text', {
      placeholder: 'Название или адрес вкладки', ariaLabel: 'Поиск по вкладкам', spellcheck: false,
      oninput: (e) => fill(e.target.value),
      onkeydown: (e) => {
        if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
          e.preventDefault();
          at = (at + (e.key === 'ArrowDown' ? 1 : found.length - 1)) % Math.max(1, found.length);
          mark_();
          list.children[at]?.scrollIntoView({ block: 'nearest' });
        } else if (e.key === 'Enter' && found[at]) choose(found[at]);
      },
    });
    dialog.replaceChildren(h('div', {}, h('h2', { style: 'margin-top:0' }, `Вкладки: ${state.tabs.length}`), input, list));
    dialog.addEventListener('close', () => { dialog.classList.remove('wide'); send('overlay', { on: false }); }, { once: true });
    dialog.classList.add('wide');
    send('overlay', { on: true });
    dialog.showModal();
    fill('');
    input.focus();
  }

  window.App = {
    searchTabs,
    state(s) {
      state = s;
      applyLook(s.settings);
      renderTabs();
      renderExtensions();
      renderBar();
      renderBookmarksBar();
      renderPanel();
      renderContent(false);
    },
    data(d) {
      if (d.suggestions) {
        if (document.activeElement !== $('address') || d.q !== $('address').value.toLowerCase()) return;
        if (!d.suggestions.length) return clearSuggestions();
        data.suggestions = d.suggestions;
        picked = -1;
        send('overlay', { on: true });
      } else if (d.secret) {
        if (d.secret.copy) {
          navigator.clipboard.writeText(d.secret.password).then(
            () => App.toast('Пароль скопирован'),
            () => App.toast('Не удалось скопировать. Нажмите «Показать»'));
          return;
        }
        shown.set(d.secret.index, d.secret.password);
      } else {
        if (d.report) importing = false;
        if (d.passwords) shown.clear();
        Object.assign(data, d);
      }
      if (state) rerender();
    },
    toast(text) {
      const t = $('toast');
      t.textContent = text;
      t.hidden = false;
      clearTimeout(t.timer);
      t.timer = setTimeout(() => { t.hidden = true; }, 6000);
    },
    focusAddress() {
      $('address').focus();
      $('address').select();
    },
  };

  $('new-tab').onclick = () => send('newTab');
  $('tab-search').onclick = () => App.searchTabs();
  $('back').onclick = () => send('back');
  $('forward').onclick = () => send('forward');
  $('reload').onclick = () => send('reload');
  $('star').onclick = () => send('bookmark');
  $('shield').onclick = () => send('panel', { name: 'shield' });
  $('menu').onclick = () => send('panel', { name: 'menu' });
  $('easy').onclick = () => send('panel', { name: 'customize' });
  $('install').onclick = () => send('extensionInstall', { source: state.url });
  $('side-extensions').onclick = () => {
    if (state.view !== 'settings') send('view', { name: 'settings' });
    setTimeout(() => [...document.querySelectorAll('.settings h2')].find((t) => t.textContent === 'Расширения')?.scrollIntoView(), 400);
  };
  addEventListener('keydown', (e) => { if (state.settings.key_sounds) qvirqTyped(e, state.settings.key_volume); }, true);
  for (const b of document.querySelectorAll('[data-side]')) {
    // «Начальная страница» открывает новую вкладку, остальные кнопки переключают раздел.
    b.onclick = () => (b.dataset.side === 'page' ? send('newTab') : send('view', { name: state.view === b.dataset.side ? 'page' : b.dataset.side }));
  }
  $('home').onclick = () => send('home');
  $('downloads').onclick = () => send('downloads');
  // Щелчок по интерфейсу мимо окошка загрузок убирает его.
  addEventListener('pointerdown', (e) => {
    if (state.downloads?.open && !e.target.closest('#downloads')) send('downloadsPopup', { open: false });
    if (state.extOpen && !e.target.closest('#ext')) send('extensionPopupClose');
  }, true);
  for (const b of document.querySelectorAll('[data-window]')) b.onclick = () => send('window', { action: b.dataset.window });
  // Окно без системной рамки: перетаскивание и изменение размера просим у приложения.
  $('strip').addEventListener('mousedown', (e) => {
    if (e.button !== 0 || !['strip', 'drag', 'tabs'].includes(e.target.id)) return;
    if (e.detail === 2) send('window', { action: 'maximize' });
    else send('drag');
  });
  for (const i of document.querySelectorAll('#edges i')) {
    i.onmousedown = (e) => { if (e.button === 0) send('resize', { edge: i.dataset.edge }); };
  }
  $('vpn').onclick = () => send('vpn', { on: state.settings.vpn === 'off' });
  for (const b of document.querySelectorAll('[data-save]')) {
    b.onclick = () => send('savePassword', { save: b.dataset.save === '1' });
  }

  const address = $('address');
  address.addEventListener('focus', () => setTimeout(() => address.select()));
  address.addEventListener('input', () => {
    if (address.value.trim().length < 2) clearSuggestions();
    else send('suggest', { q: address.value });
  });
  address.addEventListener('blur', () => clearSuggestions());
  address.addEventListener('keydown', (e) => {
    const list = data.suggestions || [];
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      if (!list.length) return;
      picked = (picked + (e.key === 'ArrowDown' ? 1 : list.length)) % list.length;
      if (picked < 0) picked = list.length - 1;
      $('s' + picked)?.focus({ focusVisible: true });
      address.focus();
      for (let i = 0; i < list.length; i++) $('s' + i)?.parentElement.style.setProperty('background', i === picked ? 'var(--field)' : '');
    } else if (e.key === 'Escape') {
      clearSuggestions();
      address.value = state.url;
      address.select();
    }
  });
  $('address-form').onsubmit = (e) => {
    e.preventDefault();
    const choice = data.suggestions?.[picked];
    const value = choice ? choice.url : address.value;
    if (value.trim()) go(value);
  };

  addEventListener('keydown', (e) => {
    const map = { KeyA: e.shiftKey ? 'search-tabs' : null, KeyJ: 'downloads', KeyB: e.shiftKey ? 'bar' : null, KeyT: e.shiftKey ? 'reopen' : 'new', KeyW: 'close', KeyL: 'address', KeyD: 'bookmark', KeyH: 'history', Tab: e.shiftKey ? 'prev' : 'next' };
    let name = e.ctrlKey && (map[e.code] || (/^Digit[1-9]$/.test(e.code) && 't' + e.code.slice(5)));
    if (name) { e.preventDefault(); send('key', { name }); }
    if (e.key === 'F5') { e.preventDefault(); send('reload'); }
    if (e.key === 'F11') { e.preventDefault(); send('key', { name: 'fullscreen' }); }
  });
  addEventListener('contextmenu', (e) => { if (e.target.tagName !== 'INPUT') e.preventDefault(); });

  send('ready');
})();
