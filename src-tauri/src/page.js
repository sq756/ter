// Injected into every native page before its own scripts.
(() => {
  if (window !== window.top) return;
  const send = (path, query) => { location.href = `ter-page:${path}?${new URLSearchParams(query)}`; };
  const byId = id => document.querySelector(`[data-ter-id="${id}"]`);
  window.TerAgent = {
    answer: (token, text) => send('text', { token, text: text.slice(0, 100_000) }),
    dom() {
      let id = 0;
      document.querySelectorAll('[data-ter-id]').forEach(el => el.removeAttribute('data-ter-id'));
      const lines = [...document.querySelectorAll('a, button, input, textarea, select, [role=button], [onclick]')]
        .filter(el => el.checkVisibility?.({ opacityProperty: true, visibilityProperty: true }) ?? el.offsetParent)
        .map(el => {
          el.setAttribute('data-ter-id', ++id);
          const value = el.type === 'password' ? '' : el.value;
          const text = (el.innerText || value || el.placeholder || el.ariaLabel || '').trim().replace(/\s+/g, ' ').slice(0, 40);
          return `- [${el.tagName} #${id}: ${text || 'NODE'}]`;
        });
      return `### CYBER_DOM_SNAPSHOT\n\n${lines.join('\n')}\n`;
    },
    scrape(selector) {
      const texts = [...document.querySelectorAll(selector)].map(el => el.innerText.trim()).filter(Boolean);
      return `### SCRAPED_DATA (${selector})\n\n${texts.join('\n')}\n`;
    },
    click: id => byId(id)?.click(),
    type(id, text) {
      const el = byId(id);
      if (!el) return;
      el.focus();
      // The native setter lets frameworks such as React notice the change.
      const proto = el instanceof HTMLTextAreaElement ? HTMLTextAreaElement : HTMLInputElement;
      Object.getOwnPropertyDescriptor(proto.prototype, 'value').set.call(el, text);
      for (const type of ['input', 'change']) el.dispatchEvent(new Event(type, { bubbles: true }));
    },
  };
  addEventListener('contextmenu', e => {
    e.preventDefault();
    send('menu', { x: e.clientX, y: e.clientY });
  });
})();
