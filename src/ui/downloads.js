'use strict';
(() => {
  const $ = (id) => document.getElementById(id);
  const send = (cmd, extra = {}) => window.ipc.postMessage(JSON.stringify({ cmd, ...extra }));
  const rows = new Map();
  const PATHS = {
    pause: 'M7 5v10M13 5v10', resume: 'M7 4.5l8 5.5-8 5.5z', cancel: 'M5 5l10 10M15 5L5 15',
    folder: 'M2.5 5.5h5l2 2h8v8h-15z', retry: 'M15.5 9a5.5 5.5 0 1 0-1.6 4.4M15.8 4.5V9h-4.5', check: 'M4 10.5l4 4 8-9',
  };
  const svg = (name) => `<svg viewBox="0 0 20 20" aria-hidden="true"><path d="${PATHS[name]}"/></svg>`;
  $('close').innerHTML = svg('cancel');

  const size = (n) => {
    const units = ['Б', 'КБ', 'МБ', 'ГБ'];
    let i = 0;
    while (n >= 1024 && i < 3) { n /= 1024; i++; }
    return `${n.toLocaleString('ru', { maximumFractionDigits: i > 1 ? 1 : 0 })} ${units[i]}`;
  };
  const left = (s) => (s < 60 ? `${Math.ceil(s)} с` : s < 3600 ? `${Math.ceil(s / 60)} мин` : `${Math.ceil(s / 3600)} ч`);

  function status(row, d) {
    if (d.state === 'go') {
      const now = performance.now();
      if (!row.since) { row.since = now; row.from = d.received; }
      else if (now - row.since > 700) {
        row.speed = ((d.received - row.from) * 1000) / (now - row.since);
        row.since = now; row.from = d.received;
      }
      const parts = [d.total > 0 ? `${size(d.received)} из ${size(d.total)}` : size(d.received)];
      if (row.speed > 0) parts.push(`${size(row.speed)}/с`);
      if (row.speed > 0 && d.total > 0) parts.push(`ещё ${left((d.total - d.received) / row.speed)}`);
      return parts.join(', ');
    }
    row.since = 0; row.speed = 0;
    if (d.state === 'paused') return `Пауза, ${size(d.received)}${d.total > 0 ? ` из ${size(d.total)}` : ''}`;
    if (d.state === 'failed') return 'Не скачалось';
    if (d.state === 'cancelled') return 'Отменено';
    if (d.missing) return 'Файл удалён или перемещён';
    return size(d.received || d.total);
  }

  function button(name, title, action, id) {
    const b = document.createElement('button');
    b.className = 'icon';
    b.title = title;
    b.setAttribute('aria-label', title);
    b.innerHTML = svg(name);
    b.onclick = (e) => { e.stopPropagation(); send('downloadAction', { id, action }); };
    return b;
  }

  function create(d) {
    const li = document.createElement('li');
    li.innerHTML = '<span class="kind"></span><div class="about"><button class="name"></button><small></small><div class="track"><i></i></div></div><div class="acts"></div>';
    const ext = d.name.includes('.') ? d.name.split('.').pop().slice(0, 4) : 'файл';
    const row = {
      li, ext, kind: li.querySelector('.kind'), name: li.querySelector('.name'), note: li.querySelector('small'),
      bar: li.querySelector('.track i'), acts: li.querySelector('.acts'), state: '',
    };
    row.name.textContent = d.name;
    row.name.title = d.path;
    row.name.onclick = () => send('downloadAction', { id: d.id, action: 'open' });
    return row;
  }

  function update(row, d) {
    row.note.textContent = status(row, d);
    const unknown = d.total <= 0 && d.state === 'go';
    row.li.classList.toggle('unknown', unknown);
    if (!unknown) row.bar.style.transform = `scaleX(${d.total > 0 ? Math.min(1, d.received / d.total) : 0})`;
    const key = d.state + (d.missing ? '!' : '');
    if (row.state === key) return;
    const finished = d.state === 'done' && (row.state === 'go' || row.state === 'paused');
    row.state = key;
    row.li.dataset.state = d.missing ? 'failed' : d.state;
    row.kind.textContent = row.ext;
    if (finished) {
      row.kind.innerHTML = svg('check');
      row.li.classList.add('finished');
      setTimeout(() => { row.li.classList.remove('finished'); row.kind.textContent = row.ext; }, 1800);
    }
    row.name.disabled = d.state !== 'done' || !!d.missing;
    const id = d.id;
    row.acts.replaceChildren(...(
      d.state === 'go' ? [button('pause', 'Приостановить', 'pause', id), button('cancel', 'Отменить', 'cancel', id)]
      : d.state === 'paused' ? [button('resume', 'Продолжить', 'resume', id), button('cancel', 'Отменить', 'cancel', id)]
      : d.state === 'done' ? [button('folder', 'Показать в папке', 'folder', id), button('cancel', 'Убрать из списка', 'remove', id)]
      : [button('retry', 'Скачать заново', 'retry', id), button('cancel', 'Убрать из списка', 'remove', id)]
    ));
  }

  // Окошко, открывшееся само, убирается через несколько секунд после конца загрузок.
  let timer = 0, busy = false, hovered = false, pinned = false;
  function arm() {
    clearTimeout(timer);
    if (!busy && !hovered && !pinned && !document.hasFocus()) timer = setTimeout(() => send('downloadsPopup', { open: false }), 6000);
  }

  function fit() {
    requestAnimationFrame(() => send('popupHeight', { height: Math.ceil($('box').getBoundingClientRect().height) }));
  }

  window.Downloads = {
    show(items, byUser) {
      const seen = new Set();
      items.forEach((d, i) => {
        seen.add(d.id);
        let row = rows.get(d.id);
        if (!row) { row = create(d); rows.set(d.id, row); }
        update(row, d);
        if ($('list').children[i] !== row.li) $('list').insertBefore(row.li, $('list').children[i] || null);
      });
      for (const [id, row] of rows) if (!seen.has(id)) { row.li.remove(); rows.delete(id); }
      $('empty').hidden = items.length > 0;
      $('clear').hidden = !items.some((d) => d.state !== 'go' && d.state !== 'paused');
      busy = items.some((d) => d.state === 'go');
      if (byUser !== undefined) pinned = byUser;
      arm();
      fit();
    },
    opened(byUser) {
      pinned = byUser;
      const box = $('box');
      box.classList.remove('in');
      void box.offsetWidth;
      box.classList.add('in');
      $('list').scrollTop = 0;
      arm();
    },
    look(l) {
      const root = document.documentElement;
      root.style.setProperty('--h', l.h);
      root.style.setProperty('--k', l.k);
      root.dataset.mode = l.mode;
      root.dataset.style = l.style;
    },
  };

  $('close').onclick = () => send('downloadsPopup', { open: false });
  $('all').onclick = () => send('view', { name: 'downloads' });
  $('folder').onclick = () => send('downloadAction', { id: 0, action: 'directory' });
  $('clear').onclick = () => send('downloadAction', { id: 0, action: 'clear' });
  addEventListener('keydown', (e) => { if (e.key === 'Escape') send('downloadsPopup', { open: false }); });
  addEventListener('blur', () => send('downloadsPopup', { open: false }));
  addEventListener('focus', () => clearTimeout(timer));
  addEventListener('pointerenter', () => { hovered = true; clearTimeout(timer); }, true);
  document.documentElement.addEventListener('mouseleave', () => { hovered = false; arm(); });
  document.documentElement.addEventListener('mouseenter', () => { hovered = true; clearTimeout(timer); });
  addEventListener('contextmenu', (e) => e.preventDefault());
  send('popupReady');
})();
