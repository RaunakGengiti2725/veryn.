(() => {
  const input = document.querySelector('input[type=search]');
  if (!input) return;
  const filters = document.querySelectorAll('[data-filter]');
  const rows = Array.from(document.querySelectorAll('.route'), route => ({
    route,
    name: route.querySelector('.entry').innerText.toLowerCase(),
    items: route.querySelectorAll('[data-state]')
  }));
  let active = 'all';
  function update() {
    const term = input.value.trim().toLowerCase();
    let total = 0;
    for (const {route, name, items} of rows) {
      let hits = 0;
      if (name.includes(term)) {
        for (const item of items) {
          item.hidden = active !== 'all' && item.dataset.state !== active;
          if (!item.hidden && item.classList.contains('flow')) hits++;
        }
      }
      route.hidden = hits === 0;
      total += hits;
    }
    document.getElementById('count').textContent = total + (total === 1 ? ' operation' : ' operations');
    document.getElementById('none').hidden = !!total;
  }
  for (const button of filters) {
    button.addEventListener('click', () => {
      active = button.dataset.filter;
      for (const b of filters) b.setAttribute('aria-pressed', b === button);
      update();
    });
  }
  input.parentElement.hidden = false;
  input.addEventListener('input', update);
  update();
})();
