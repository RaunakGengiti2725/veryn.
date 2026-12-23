(() => {
  const root = document.documentElement;
  const snapshots = Array.from(document.querySelectorAll('.snapshot'));
  const graph = document.querySelector('.review');
  if (graph) {
    const diff = document.createElement('button');
    diff.dataset.show = 'Diff';
    diff.textContent = 'Diff';
    document.querySelector('.switch').append(diff);
    const dialog = graph.querySelector('dialog');
    const drawer = dialog.querySelector('.drawer');
    function openSource(node) {
      drawer.replaceChildren();
      if (node.dataset.peer) {
        const reason = document.createElement('p');
        reason.textContent = node.getAttribute('aria-label') || node.textContent;
        drawer.append(reason);
      }
      for (const id of [node.dataset.open, node.dataset.peer]) {
        if (id) drawer.append(document.getElementById(id).content.cloneNode(true));
      }
      for (const related of drawer.querySelectorAll('[data-related]')) {
        related.replaceWith(document.getElementById(related.dataset.related).content.cloneNode(true));
      }
      const fix = graph.querySelector('.fix');
      if (graph.dataset.mode !== 'Before' && fix && drawer.querySelector('[data-tone=red], [data-tone=amber]')) {
        const action = document.createElement('button');
        action.textContent = fix.querySelector('button').textContent;
        action.className = 'copy-fix';
        action.onclick = () => {
          dialog.close();
          fix.querySelector('button').click();
        };
        drawer.prepend(action);
      }
      dialog.showModal();
      dialog.scrollTop = 0;
    }
    const primary = graph.querySelector('.fix button');
    for (const el of graph.querySelectorAll('[data-open]')) {
      if (primary && el.matches(':is(.node,.compact-node):is([data-tone=red],[data-tone=amber])')) {
        const action = document.createElement('button');
        action.className = 'quick';
        action.textContent = primary.textContent;
        action.onclick = () => primary.click();
        const pair = document.createElement('div');
        pair.className = 'action-pair';
        el.replaceWith(pair);
        pair.append(el, action);
      }
      el.addEventListener('click', () => openSource(el));
      if (el.tagName === 'g') el.addEventListener('keydown', e => {
        if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); openSource(el); }
      });
    }
  }
  const switches = document.querySelectorAll('[data-show]');
  const theme = document.querySelector('.theme');
  const feedback = document.querySelector('.feedback');
  let active = snapshots[0];

  function show(name) {
    if (graph) {
      graph.dataset.mode = name;
      const side = name.toLowerCase();
      for (const el of graph.querySelectorAll('.node,.compact-node')) {
        const title = el.querySelector('b'), path = el.querySelector('code');
        const label = el.querySelector('.node-label');
        if (!el.dataset.diff) {
          el.dataset.diff = title.textContent;
          el.dataset.diffTone = el.dataset.tone;
          el.dataset.path = path.textContent;
          el.dataset.label = label.textContent;
          if (el.hasAttribute('data-change')) el.dataset.changedFile = 'true';
        }
        const old = name === 'Before' && el.dataset.old;
        path.textContent = old || el.dataset.path;
        title.textContent = old ? old.split('/').pop() : el.dataset[side] || el.dataset.diff;
        el.dataset.tone = el.dataset[side + 'Tone'] || el.dataset.diffTone;
        label.textContent = el.dataset.before && name !== 'Diff' ? name + ' · Auth policy' : el.dataset.label;
        if (el.dataset.changedFile) el.toggleAttribute('data-change', name !== 'Before');
        if (name === 'Before' && !el.dataset.before) {
          label.textContent = 'Before · See recorded evidence';
          const evidence = document.getElementById(el.dataset.open).content;
          if (evidence.querySelector('[data-related]')) title.textContent = 'No earlier result recorded';
        }
        if (name === 'Before' && !['red', 'amber'].includes(el.dataset.beforeTone)) {
          el.dataset.tone = 'neutral';
        }
        if (el.dataset.absent === name && !(name === 'Before' && el.dataset.before)) {
          el.dataset.tone = name === 'Before' ? 'neutral' : 'gray';
          label.textContent = name === 'Before' ? 'Added later' : 'Deleted · Before only';
        }
        if (el.parentElement.classList.contains('action-pair')) {
          el.nextElementSibling.hidden = name === 'Before' || name === el.dataset.absent;
        }
      }
    }
    else for (const page of snapshots) {
      page.hidden = page.dataset.snapshot !== name;
      if (!page.hidden) active = page;
    }
    for (const button of switches) button.setAttribute('aria-pressed', button.dataset.show === name);
    feedback.textContent = '';
  }

  function setup(page) {
    const input = page.querySelector('input[type=search]');
    if (!input) return;
    const filters = page.querySelectorAll('[data-filter]');
    const rows = Array.from(page.querySelectorAll('.route'), route => ({
      route,
      name: Array.from(route.querySelectorAll('.entry b, .entry small'), el => el.textContent).join(' ').toLowerCase(),
      items: route.querySelectorAll('[data-state]')
    }));
    let filter = 'all';
    function update() {
      const term = input.value.trim().toLowerCase();
      let total = 0;
      for (const {route, name, items} of rows) {
        let hits = 0;
        if (name.includes(term)) {
          for (const item of items) {
            item.hidden = filter !== 'all' && item.dataset.state !== filter;
            if (!item.hidden && item.classList.contains('flow')) hits++;
          }
        }
        route.hidden = hits === 0;
        total += hits;
      }
      page.querySelector('.count').textContent = total + (total === 1 ? ' operation' : ' operations');
      page.querySelector('.none').hidden = !!total;
    }
    for (const button of filters) {
      button.addEventListener('click', () => {
        filter = button.dataset.filter;
        for (const b of filters) b.setAttribute('aria-pressed', b === button);
        update();
      });
    }
    input.parentElement.hidden = false;
    input.addEventListener('input', update);
    update();
  }

  for (const button of document.querySelectorAll('.copy-fix')) {
    button.hidden = false;
    const label = button.textContent;
    button.addEventListener('click', async () => {
      const field = button.nextElementSibling;
      try {
        await navigator.clipboard.writeText(field.value);
        field.hidden = true;
        button.textContent = 'Copied';
        setTimeout(() => { button.textContent = label; }, 2000);
      } catch {
        field.hidden = false;
        field.focus();
        field.select();
        button.textContent = 'Select and copy below';
      }
    });
  }

  // Export aggregate counts only. Do not put paths or source text in a share card.
  function shareCard() {
    const snapshotName = graph ? graph.dataset.mode : active.dataset.snapshot;
    const dark = root.classList.contains('dark');
    const ink = dark ? '#f3f6fa' : '#19283b';
    const muted = dark ? '#b2bfd1' : '#536479';
    const canvas = document.createElement('canvas');
    canvas.width = 2400;
    canvas.height = 1260;
    const ctx = canvas.getContext('2d');
    ctx.scale(2, 2);
    ctx.fillStyle = dark ? '#101925' : '#f6f8fb';
    ctx.fillRect(0, 0, 1200, 630);
    function line(value, x, y, size, color, max) {
      ctx.fillStyle = color;
      ctx.font = '600 ' + size + 'px system-ui, sans-serif';
      ctx.fillText(value, x, y, max);
    }
    ctx.save();
    ctx.translate(61, 45);
    ctx.scale(2, 2);
    ctx.strokeStyle = dark ? '#8cf1cf' : '#087553';
    ctx.lineWidth = 2;
    ctx.stroke(new Path2D(document.querySelector('.logo path').getAttribute('d')));
    ctx.restore();
    line('veryn.', 119, 83, 40, ink, 240);
    line(graph ? 'Comparison' : active.querySelector('h2').textContent, 945, 82, 27, muted, 190);
    line(graph ? 'Change review' : 'Authorization map', 64, 172, 58, ink, 1050);
    const stats = Array.from(active.querySelectorAll('.filters button b'));
    if (graph) {
      active.querySelectorAll('.trust div').forEach((badge, i) => {
        const y = 236 + 66 * i;
        line(badge.querySelector('dt').textContent, 64, y, 25, muted, 288);
        line(badge.querySelector('dd').textContent, 365, y, 26, getComputedStyle(badge).color, 762);
        const reason = badge.querySelector('small');
        if (reason) line(reason.textContent, 365, y + 24, 18, muted, 762);
      });
      line('Parsed imports · See the offline report for evidence and limits', 64, 583, 24, muted, 1070);
    } else {
    if (stats.length) {
      stats.forEach((count, i) => {
        const x = 64 + i * (1080 / stats.length);
        line(count.textContent, x, 278, 65, getComputedStyle(count.parentElement).getPropertyValue('--tone'), 240);
        line(['Established', 'Finding', 'Unknown', 'Other'][i], x, 320, 26, muted, 235);
      });
    } else {
      line('No operations to map', 64, 270, 40, muted, 1040);
    }
    active.querySelectorAll('.trust div').forEach((badge, i) => {
      const x = 64 + 540 * (i % 2), y = 395 + 78 * Math.floor(i / 2);
      line(badge.querySelector('dt').textContent, x, y, 21, muted, 515);
      line(badge.querySelector('dd').textContent, x, y + 34, 26, ink, 515);
    });
    const notice = active.querySelector('.notice');
    const scope = notice ? (notice.classList.contains('partial') ? 'Incomplete scan' : 'Project coverage not recorded') : 'Complete scan';
    line(scope + '  ·  All recorded operations under the policy model', 64, 583, 24, ink, 1070);
    }
    canvas.toBlob(blob => {
      if (!blob) { feedback.textContent = 'PNG export failed.'; return; }
      const link = document.createElement('a');
      link.download = 'veryn-' + snapshotName.toLowerCase() + '.png';
      link.href = URL.createObjectURL(blob);
      link.click();
      setTimeout(() => URL.revokeObjectURL(link.href), 30000);
    }, 'image/png');
  }

  snapshots.forEach(setup);
  show(graph ? 'Diff' : 'After');
  for (const b of switches) b.addEventListener('click', () => show(b.dataset.show));
  theme.addEventListener('click', () => {
    const dark = root.classList.toggle('dark');
    theme.querySelector('span').textContent = dark ? 'Light' : 'Dark';
  });
  document.querySelector('.export').addEventListener('click', () => {
    try { shareCard(); } catch { feedback.textContent = 'PNG export failed.'; }
  });
  document.querySelector('.actions').hidden = false;
})();
// Inline code gives cards variable heights. Measure the actual rows without
// changing the recorded graph, the trace or the full connection index.
(() => {
  const root = document.querySelector('.review');
  const grid = root?.querySelector('.grid');
  if (!grid?.querySelector('.preview')) return;
  const cards = new Map(Array.from(grid.querySelectorAll('.node,.compact-node'),
    el => [el.dataset.open, el]));
  const rows = [];
  for (const group of grid.querySelectorAll('.cluster')) {
    const svg = group.querySelector('.wires');
    const first = group.querySelector('.lane');
    const lane = el => el.closest('.lane') === first ? 20 : 370;
    const wires = [];
    for (const wire of svg.querySelectorAll('g[data-peer]')) {
      const from = cards.get(wire.dataset.open);
      const to = cards.get(wire.dataset.peer);
      if (from && to) wires.push({wire, from, to, left: lane(from), right: lane(to)});
    }
    rows.push({svg, wires});
  }

  // Review lines span the whole grid, including the expanded rows past
  // the first six cards. They are independent of the import arrows.
  const make = tag => document.createElementNS('http://www.w3.org/2000/svg', tag);
  const layer = make('svg');
  layer.setAttribute('class', 'wires review-wires');
  layer.setAttribute('aria-hidden', 'true');
  const links = [];
  for (const reason of grid.querySelectorAll('.review-reason[data-file]')) {
    const file = cards.get(reason.dataset.file);
    const target = reason.closest('button');
    const unit = file?.querySelector('.declaration[data-unit="' + reason.dataset.unit + '"]');
    if (!unit || !target) continue;
    const link = make('g');
    link.setAttribute('class', 'review-link');
    const path = make('path'), dot = make('circle');
    dot.setAttribute('r', '4');
    link.append(path, dot);
    layer.append(link);
    links.push({file, unit, reason, target, link, path, dot});
  }
  if (links.length) grid.append(layer);
  for (const more of grid.querySelectorAll('.more')) {
    if (!more.querySelector('.compact-node:not(:has(.review-reason))')) more.classList.add('only-signals');
  }

  function redraw() {
    const frame = grid.getBoundingClientRect();
    if (!frame.width || innerWidth <= 940) return;
    const bounds = new Map(Array.from(cards.values(), el => [el, el.getBoundingClientRect()]));
    const middle = r => r.top + r.height / 2;
    for (const {svg, wires} of rows) {
      const box = svg.getBoundingClientRect();
      if (!box.height) continue;
      svg.setAttribute('viewBox', '0 0 1000 ' + box.height);
      for (const {wire, from, to, left, right} of wires) {
        const x = left < right ? left + 260 : left;
        const end = left > right ? right + 260 : right;
        const y = middle(bounds.get(from)) - box.top - 2;
        const dest = middle(bounds.get(to)) - box.top + 2;
        const mid = left === right ? x - 16 : 325;
        const tail = end + (x <= end ? -10 : 10);
        wire.querySelector('path').setAttribute('d', 'M' + x + ' ' + y + ' C' + mid + ' ' + y + ' ' + mid + ' ' + dest + ' ' + end + ' ' + dest);
        const arrow = wire.querySelector('.arrow');
        if (arrow) arrow.setAttribute('points', [end,dest,tail,dest-5,tail,dest+5].join(' '));
        const dot = wire.querySelector('circle');
        if (dot) dot.setAttribute('cy', dest);
        const label = wire.querySelector('text');
        if (label) {
          const center = (y + dest) / 2;
          if (label.hasAttribute('transform')) label.setAttribute('transform', 'translate(' + (x - 10) + ' ' + center + ') rotate(-90)');
          else label.setAttribute('y', center - 6);
        }
      }
      svg.classList.add('measured');
    }
    for (const {file,unit,reason,target,link,path,dot} of links) {
      const left = bounds.get(file), right = bounds.get(target);
      const start = unit.getBoundingClientRect(), finish = reason.getBoundingClientRect();
      if (!start.height || !finish.height) {
        link.setAttribute('visibility', 'hidden');
        continue;
      }
      link.removeAttribute('visibility');
      const x = left.right - frame.left, end = right.left - frame.left;
      const a = middle(start) - frame.top, b = middle(finish) - frame.top;
      const mid = (x + end) / 2;
      path.setAttribute('d', 'M' + x + ' ' + a + ' C' + mid + ' ' + a + ' ' + mid + ' ' + b + ' ' + end + ' ' + b);
      dot.setAttribute('cx', end);
      dot.setAttribute('cy', b);
    }
  }
  if ('ResizeObserver' in window) {
    const observer = new ResizeObserver(redraw);
    observer.observe(grid);
    for (const card of cards.values()) observer.observe(card);
  }
  new MutationObserver(redraw).observe(root, {attributes: true, attributeFilter: ['data-mode']});
  grid.addEventListener('toggle', redraw, true);
  redraw();
})();
