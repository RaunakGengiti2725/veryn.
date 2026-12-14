"use strict";
document.addEventListener("DOMContentLoaded", () => {
  const {nodes, edges} = JSON.parse(document.getElementById("veryn-data").textContent);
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
    for (const edge of edges) {
      const offset = edge.class === "Convention" ? 6 : 0;
      pen.strokeStyle = colors[edge.class];
      pen.lineWidth = edge.change === "gained" ? 4 : 2;
      pen.setLineDash(edge.change === "lost" ? [6, 5] : offset ? [2, 4] : []);
      pen.beginPath();
      for (const index of edge.path) {
        const p = points[index];
        pen.lineTo(p.x + offset, p.y);
      }
      pen.stroke();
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
      const text = nodes[i].label[0];
      const caption = text.length > 25 ? text.slice(0, 22) + "..." : text;
      pen.fillStyle = "#183249";
      pen.strokeText(caption, x, y - 18);
      pen.fillText(caption, x, y - 18);
    }
  }

  function select(index) {
    selected = (index + nodes.length) % nodes.length;
    const node = nodes[selected];
    byId("kind").textContent = `${node.kind} / ${selected + 1} of ${nodes.length}`;
    byId("name").textContent = node.label[0];
    byId("location").textContent = node.label[1];
    byId("details").textContent = edges.filter(e => e.path.includes(selected)).map(e => {
      if (e.beforeOnly) return `lost (before only)\nBefore: ${e.previous}\n${e.id}`;
      const prior = e.previous && e.previous !== e.label ? `\nBefore: ${e.previous}` : "";
      return `${e.change ? e.change + " / " : ""}${e.class}\n${e.label}${prior}\n${e.id}`;
    }).join("\n\n") || "No obligations in this report.";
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
    e.preventDefault();
    magnify(Math.exp(-e.deltaY / 500));
  }, {passive: false});
  canvas.addEventListener("keydown", e => {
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
