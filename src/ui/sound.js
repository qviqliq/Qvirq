// Звуки печати. Щелчки синтезируются на лету, звуковых файлов нет.
const qvirqKeys = (() => {
  let ctx, noise;
  return (key, volume) => {
    ctx ||= new AudioContext();
    if (ctx.state === 'suspended') ctx.resume();
    if (!noise) {
      noise = ctx.createBuffer(1, ctx.sampleRate * 0.05, ctx.sampleRate);
      const data = noise.getChannelData(0);
      for (let i = 0; i < data.length; i++) data[i] = (Math.random() * 2 - 1) * Math.exp(-i / (ctx.sampleRate * 0.006));
    }
    const at = ctx.currentTime;
    const heavy = key === 'Enter' || key === ' ' || key === 'Backspace';
    const out = ctx.createGain();
    out.gain.value = (volume / 100) * 0.9;
    out.connect(ctx.destination);
    const click = ctx.createBufferSource();
    click.buffer = noise;
    const band = ctx.createBiquadFilter();
    band.type = 'bandpass';
    band.Q.value = 1.2;
    band.frequency.value = (heavy ? 1300 : 2600) * (0.85 + Math.random() * 0.3);
    click.connect(band).connect(out);
    click.start(at);
    const thock = ctx.createOscillator();
    const body = ctx.createGain();
    thock.frequency.setValueAtTime(heavy ? 150 : 230, at);
    thock.frequency.exponentialRampToValueAtTime(70, at + 0.04);
    body.gain.setValueAtTime(heavy ? 0.5 : 0.25, at);
    body.gain.exponentialRampToValueAtTime(0.001, at + 0.05);
    thock.connect(body).connect(out);
    thock.start(at);
    thock.stop(at + 0.06);
  };
})();
const qvirqTyped = (e, volume) => {
  const el = e.composedPath()[0];
  const editable = el && (el.isContentEditable || el.tagName === 'TEXTAREA'
    || (el.tagName === 'INPUT' && !['checkbox', 'radio', 'button', 'submit', 'range', 'color', 'file'].includes(el.type)));
  if (e.isTrusted && !e.repeat && editable && (e.key.length === 1 || e.key === 'Enter' || e.key === 'Backspace')) {
    qvirqKeys(e.key, volume);
  }
};
