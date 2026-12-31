// Преломление у краёв стекла. Для каждого размера панели строится своя карта смещения:
// в середине она нейтральная, у края тянет картинку из глубины, как выпуклая кромка линзы.
const Glass = (() => {
  const PARTS = '#toolbar, #bar, #side, #panel, .finder, .top .site, .news, dialog[open]';
  const NS = 'http://www.w3.org/2000/svg';
  const made = new Map(); // ключ размера -> номер фильтра
  let strength = 0, watcher = null, queued = false;

  /** Карта в половину размера: красный канал смещает по горизонтали, зелёный по вертикали. */
  function map(width, height, radius) {
    const w = Math.max(2, Math.round(width / 2)), h = Math.max(2, Math.round(height / 2));
    const canvas = document.createElement('canvas');
    canvas.width = w;
    canvas.height = h;
    const context = canvas.getContext('2d');
    const image = context.createImageData(w, h);
    const r = Math.min(radius / 2, w / 2, h / 2), bezel = Math.max(2, Math.min(11, w / 3, h / 3));
    for (let y = 0; y < h; y++) {
      for (let x = 0; x < w; x++) {
        // Расстояние до края прямоугольника со скруглёнными углами и направление наружу.
        const dx = x + 0.5 - w / 2, dy = y + 0.5 - h / 2;
        const qx = Math.abs(dx) - (w / 2 - r), qy = Math.abs(dy) - (h / 2 - r);
        let depth, nx = 0, ny = 0;
        if (qx > 0 && qy > 0) {
          const length = Math.hypot(qx, qy);
          depth = r - length;
          nx = qx / length;
          ny = qy / length;
        } else if (qx > qy) {
          depth = r - qx;
          nx = 1;
        } else {
          depth = r - qy;
          ny = 1;
        }
        const t = Math.max(0, 1 - Math.max(0, depth) / bezel) ** 2;
        const at = (y * w + x) * 4;
        image.data[at] = 128 - Math.sign(dx) * nx * t * 127;
        image.data[at + 1] = 128 - Math.sign(dy) * ny * t * 127;
        image.data[at + 2] = 128;
        image.data[at + 3] = 255;
      }
    }
    context.putImageData(image, 0, 0);
    return canvas.toDataURL();
  }

  function filter(width, height, radius) {
    const key = [width, height, radius].join('x');
    if (made.has(key)) return made.get(key);
    const id = 'lens' + made.size;
    const el = document.createElementNS(NS, 'filter');
    const set = (node, attrs) => Object.entries(attrs).forEach(([k, v]) => node.setAttribute(k, v));
    set(el, { id, x: 0, y: 0, width, height, filterUnits: 'userSpaceOnUse', 'color-interpolation-filters': 'sRGB' });
    const picture = document.createElementNS(NS, 'feImage');
    set(picture, { href: map(width, height, radius), x: 0, y: 0, width, height, preserveAspectRatio: 'none', result: 'map' });
    const shift = document.createElementNS(NS, 'feDisplacementMap');
    set(shift, { in: 'SourceGraphic', in2: 'map', scale: strength, xChannelSelector: 'R', yChannelSelector: 'G' });
    el.append(picture, shift);
    document.getElementById('lenses').append(el);
    made.set(key, id);
    return id;
  }

  function fit() {
    queued = false;
    for (const el of document.querySelectorAll(PARTS)) {
      watcher.observe(el);
      const width = el.offsetWidth, height = el.offsetHeight;
      if (!width || !height) continue;
      const id = filter(width, height, parseFloat(getComputedStyle(el).borderTopLeftRadius) || 0);
      el.style.setProperty('--lens', `url(#${id})`);
    }
  }
  const later = () => { if (!queued) { queued = true; requestAnimationFrame(fit); } };

  return {
    /** refraction: 0–100; on: включено ли стекло. */
    set(on, refraction) {
      strength = on ? Math.round(refraction * 0.7) : 0;
      document.querySelectorAll('#lenses feDisplacementMap').forEach((n) => n.setAttribute('scale', strength));
      if (!on) {
        watcher?.disconnect();
        watcher = null;
        return;
      }
      watcher ||= new ResizeObserver(later);
      later();
    },
    refresh() { if (watcher) later(); },
  };
})();
