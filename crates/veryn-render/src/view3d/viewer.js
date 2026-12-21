"use strict";
document.addEventListener("DOMContentLoaded", () => {
  const {nodes, edges, comparison, unplaced, details, detailsBefore, checks, roots} = JSON.parse(document.getElementById("veryn-data").textContent);
  const colors = {
    Established: "#00765f", Bounded: "#126383", Observed: "#ad3d35",
    Possible: "#a05c0c", Convention: "#715092", Conflict: "#b62356",
    Unknown: "#52667c", Removed: "#52667c", Unresolved: "#677278"
  };
  const canvas = document.querySelector("canvas");
  const pen = canvas.getContext("2d");
  const byId = id => document.getElementById(id);
  let yaw = -0.38, pitch = 0.24, zoom = 1, selected = 0;
  let points = [], drag;
  let before = false;
  let filter = "";
  let rootFilter = "";
  const oneLine = value => String(value ?? "").replace(/[\p{Cc}\u2028\u2029\u061c\u200e\u200f\u202a-\u202e\u2066-\u2069]/gu, " ");
  // Count Unicode scalars, but keep the slice boundary in UTF-16 code units.
  function shortCaption(text) {
    let count = 0;
    let prefixEnd = 0;
    for (const scalar of text) {
      count++;
      if (count > 25) return text.slice(0, prefixEnd) + "...";
      if (count <= 22) prefixEnd += scalar.length;
    }
    return text;
  }
  const captions = nodes.map((_, i) => shortCaption(oneLine(nodes[i].label[0])));
  const detail = edge => (before || edge.beforeOnly ? detailsBefore : details)?.[edge.id];
  const inReport = edge => before ? edge.beforeOnly || edge.previousClass != null : !edge.beforeOnly;
  const visible = edge => inReport(edge) && (filter === "" || detail(edge)?.check === filter)
    && (rootFilter === "" || String(edge.path[0]) === rootFilter);
  const check = byId("check");
  function fill(select, items) {
    for (const c of items) {
      const option = document.createElement("option");
      option.value = c.value;
      option.textContent = c.text;
      select.append(option);
    }
  }
  fill(check, checks);
  const root = byId("root");
  fill(root, [{value: "", text: "All entrypoints"}, ...roots.map(r => ({value: String(r.value), text: r.text}))]);
  function refreshFilter() {
    const count = predicate => new Set(edges.filter(predicate).map(e => e.id)).size;
    const text = check.selectedOptions[0].textContent;
    const rootText = root.selectedOptions[0].textContent;
    byId("filtered").textContent = filter === "" && rootFilter === "" ? "" :
      `Showing ${count(visible)} of ${count(inReport)} obligations` +
      (filter === "" ? "" : ` with check ${text}`) +
      (rootFilter === "" ? "" : ` from ${rootText}`) + ". Hidden obligations are not passes.";
    select(selected);
  }
  check.addEventListener("change", () => {
    filter = check.value;
    refreshFilter();
  });
  root.addEventListener("change", () => {
    rootFilter = root.value;
    refreshFilter();
  });
  const mark = entry => `diff: ${entry.diff ?? entry.class}${entry.attention ? " / needs attention" : ""}`;
  const rootLine = e => e.root ? `entrypoint (${e.root.side}): ${oneLine(e.root.text)}` : "entrypoint: not recorded";
  if (comparison) {
    let notice = "Red marks follow veryn diff. An edge without a red mark is not shown to be protected; Unknown stays Unknown.";
    if (!comparison.comparable || !comparison.complete || comparison.policy_changed) {
      notice += " This comparison is incomplete, not comparable or made under a changed policy, so marks may be missing.";
    }
    if (unplaced.length) {
      notice += ` ${unplaced.length} diff entries have no edge in this map.`;
      byId("unplaced").textContent = unplaced.map(e => `${oneLine(e.id)}\n${oneLine(mark(e))}\n${rootLine(e)}`).join("\n\n");
    }
    byId("notice").textContent = notice;
  }

  function draw() {
    const w = canvas.clientWidth, h = canvas.clientHeight;
    const ratio = window.devicePixelRatio || 1;
    canvas.width = Math.round(w * ratio);
    canvas.height = Math.round(h * ratio);
    pen.scale(ratio, ratio);
    const size = Math.min(w, h) * 0.30 * zoom;
    points = nodes.map(({x, y, z}, i) => {
      const horizontal = x * Math.cos(yaw) - z * Math.sin(yaw);
      const depth = x * Math.sin(yaw) + z * Math.cos(yaw);
      const vertical = y * Math.cos(pitch) - depth * Math.sin(pitch);
      const scale = 5 / (5 + depth * Math.cos(pitch) + y * Math.sin(pitch));
      return {i, x: w / 2 + size * horizontal * scale,
        y: h / 2 - size * vertical * scale, scale};
    });
    const markers = [];
    for (const edge of edges) {
      if (!visible(edge)) continue;
      const kind = before ? edge.previousClass ?? "Removed" : edge.class;
      const offset = kind === "Convention" ? 6 : 0;
      const attention = !before && edge.attention;
      const gained = !before && edge.diff === "gained";
      const lost = before ? edge.beforeOnly : edge.change === "lost";
      pen.strokeStyle = attention ? "#d01928" : colors[kind];
      pen.shadowColor = "#d01928";
      pen.shadowBlur = attention ? 12 : 0;
      pen.lineWidth = gained || (!before && !comparison && edge.change === "gained") ? 4 : 2;
      pen.setLineDash(lost ? [6, 5] : offset ? [2, 4] : []);
      pen.beginPath();
      for (const index of edge.path) {
        const p = points[index];
        pen.lineTo(p.x + offset, p.y);
      }
      pen.stroke();
      pen.shadowBlur = 0;
      if (gained) {
        // Center the marker along the projected path, not between its endpoints.
        const [a, b, c] = edge.path.map(i => points[i]);
        const left = Math.hypot(a.x - b.x, a.y - b.y);
        const right = Math.hypot(c.x - b.x, c.y - b.y);
        const end = left > right ? a : c;
        const t = Math.abs(left - right) / (2 * Math.max(left, right) || 1);
        markers.push({x: b.x + offset + t * (end.x - b.x), y: b.y + t * (end.y - b.y), color: pen.strokeStyle});
      }
    }
    pen.setLineDash([]);
    points.sort((a, b) => a.scale - b.scale);
    pen.textAlign = "center";
    pen.font = "bold 13px monospace";
    for (const {x, y, i, scale} of points) {
      const active = i === selected;
      pen.beginPath();
      pen.arc(x, y, (active ? 10 : 7) * scale, 0, Math.PI * 2);
      pen.fillStyle = active ? "#ffbe43" : "#183249";
      pen.fill();
      pen.strokeStyle = "#fff";
      pen.lineWidth = 3;
      pen.stroke();
      const caption = captions[i];
      pen.fillStyle = "#183249";
      pen.strokeText(caption, x, y - 18);
      pen.fillText(caption, x, y - 18);
    }
    // The midpoint can coincide with the guard, so paint dots above nodes.
    for (const {x, y, color} of markers) {
      pen.beginPath();
      pen.arc(x, y, 4, 0, Math.PI * 2);
      pen.fillStyle = color;
      pen.fill();
      pen.strokeStyle = "#fff";
      pen.lineWidth = 1.5;
      pen.stroke();
    }
  }

  function select(index) {
    selected = (index + nodes.length) % nodes.length;
    const node = nodes[selected];
    byId("kind").textContent = `${node.kind} / ${selected + 1} of ${nodes.length}`;
    byId("name").textContent = oneLine(node.label[0]);
    byId("location").textContent = oneLine(node.label[1]);
    byId("details").textContent = edges.filter(e => visible(e) && e.path.includes(selected)).map(e => {
      const d = detail(e);
      const lines = d ? `\ncheck: ${d.checkText}\nevidence: ${d.evidence.join("; ") || "none recorded"}\nhint: ${d.hint}` : "\nno detail recorded";
      const annotation = (e.diff ? `\n${oneLine(mark(e))}` : "") + lines;
      if (e.beforeOnly) return `lost (before only)\nBefore: ${oneLine(e.previous)}\n${oneLine(e.id)}${annotation}`;
      if (before) return `${oneLine(e.previousClass)}\n${oneLine(e.previous)}\n${oneLine(e.id)}${annotation}`;
      const prior = e.previous && e.previous !== e.label ? `\nBefore: ${oneLine(e.previous)}` : "";
      return `${e.change ? e.change + " / " : ""}${e.class}\n${oneLine(e.label)}${prior}\n${oneLine(e.id)}${annotation}`;
    }).join("\n\n") || (rootFilter ? "No matching obligations at this node. Choose All checks and All entrypoints to clear the filters." :
      filter ? "No matching obligations at this node. Choose All checks to clear the filter." : "No obligations in this report.");
    draw();
  }

  function magnify(factor) {
    zoom = Math.max(0.25, Math.min(6, zoom * factor));
    draw();
  }
  canvas.addEventListener("pointerdown", e => {
    if (drag || e.button !== 0) return;
    canvas.setPointerCapture(e.pointerId);
    drag = {id: e.pointerId, x: e.clientX, y: e.clientY, yaw, pitch, moved: false};
  });
  canvas.addEventListener("pointermove", e => {
    if (drag?.id !== e.pointerId) return;
    const dx = e.clientX - drag.x, dy = e.clientY - drag.y;
    if (!drag.moved && Math.hypot(dx, dy) < 4) return;
    drag.moved = true;
    yaw = drag.yaw + dx / 120;
    pitch = Math.max(-1.3, Math.min(1.3, drag.pitch + dy / 120));
    draw();
  });
  canvas.addEventListener("pointerup", e => {
    if (drag?.id !== e.pointerId || drag.moved) return;
    const hit = points.findLast(p => Math.hypot(p.x - e.offsetX, p.y - e.offsetY) < 20);
    if (hit) select(hit.i);
  });
  canvas.addEventListener("lostpointercapture", () => { drag = null; });
  canvas.addEventListener("wheel", e => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.deltaY === 0) return;
    e.preventDefault();
    magnify(Math.exp(-e.deltaY / 500));
  }, {passive: false});
  canvas.addEventListener("keydown", e => {
    if (e.ctrlKey || e.metaKey || e.altKey || e.isComposing) return;
    switch (e.key) {
      case "ArrowLeft": select(selected - 1); break;
      case "ArrowRight": select(selected + 1); break;
      case "ArrowUp": yaw += 0.2; draw(); break;
      case "ArrowDown": yaw -= 0.2; draw(); break;
      case "+": magnify(1.2); break;
      case "-": magnify(1 / 1.2); break;
      default: return;
    }
    e.preventDefault();
  });
  for (const id of ["show-after", "show-before"]) {
    byId(id)?.addEventListener("click", () => {
      before = id === "show-before";
      byId("show-before").setAttribute("aria-pressed", String(before));
      byId("show-after").setAttribute("aria-pressed", String(!before));
      refreshFilter();
    });
  }
  byId("next").addEventListener("click", () => select(selected + 1));
  byId("prev").addEventListener("click", () => select(selected - 1));
  byId("reset").addEventListener("click", () => {
    yaw = -0.38;
    pitch = 0.24;
    zoom = 1;
    draw();
  });
  new ResizeObserver(draw).observe(canvas);
  select(0);
});
