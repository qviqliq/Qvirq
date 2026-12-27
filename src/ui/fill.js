(origin, username, password) => {
  if (location.origin !== origin) return;
  // Если человек сам что-то набирал или стирал, на этой странице больше ничего не подставляем.
  const guard = (window.__qvirqFill ||= { edited: false, done: new WeakSet(), stop: null });
  if (!guard.stop) {
    const touched = (e) => {
      if (e.isTrusted && e.target instanceof HTMLInputElement) {
        guard.edited = true;
        guard.observer?.disconnect();
      }
    };
    addEventListener('beforeinput', touched, true);
    addEventListener('keydown', (e) => { if (e.key === 'Backspace' || e.key === 'Delete') touched(e); }, true);
    guard.stop = touched;
  }
  if (guard.edited) return;
  const set = (el, value) => {
    // Каждое поле заполняется один раз: очищенное не заполняется заново.
    if (guard.done.has(el)) return;
    guard.done.add(el);
    if (el.value) return;
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value').set.call(el, value);
    el.dispatchEvent(new Event('input', { bubbles: true }));
    el.dispatchEvent(new Event('change', { bubbles: true }));
  };
  const fill = () => {
    if (guard.edited) return true;
    const pass = [...document.querySelectorAll('input[type=password]')]
      .find((e) => e.offsetParent && e.autocomplete !== 'new-password');
    const inputs = [...(pass?.form || document).querySelectorAll('input')];
    const before = pass ? inputs.slice(0, inputs.indexOf(pass)).reverse() : inputs;
    const user = before.find((e) => ['text', 'email', 'tel'].includes(e.type) && e.offsetParent
      && (pass || e.autocomplete.includes('username')));
    if (user && username) set(user, username);
    if (pass) set(pass, password);
    return !!pass;
  };
  guard.observer?.disconnect();
  if (fill()) return;
  const observer = new MutationObserver(() => { if (fill()) observer.disconnect(); });
  guard.observer = observer;
  observer.observe(document.documentElement, { childList: true, subtree: true, attributes: true });
  setTimeout(() => observer.disconnect(), 30000);
}
