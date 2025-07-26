"use strict";
const $ = s => document.querySelector(s);
const SVG = "http://www.w3.org/2000/svg";
/** Set text with textContent so the browser treats it as plain text. */
function el(tag, attrs = {}, ...kids) {
  const e = attrs.svg ? document.createElementNS(SVG, tag) : document.createElement(tag);
  for (const [k, v] of Object.entries(attrs)) if (k !== "svg" && v !== undefined && v !== false) e.setAttribute(k, v);
  e.append(...kids.map(k => k instanceof Node ? k : String(k)));
  return e;
}
const s = (tag, attrs, ...kids) => el(tag, {...attrs, svg: true}, ...kids);
const words = t => t.replaceAll("_", " ");
const cap = t => t[0].toUpperCase() + t.slice(1);

const tip = $("#tip");
function hover(target, value, lines) {
  const show = (x, y) => {
    tip.replaceChildren(el("b", {}, value), ...lines.map(l => el("span", {}, l)));
    tip.hidden = false;
    const r = tip.getBoundingClientRect();
    tip.style.left = Math.max(8, Math.min(x + 14, innerWidth - r.width - 8)) + "px";
    tip.style.top = (y + r.height + 20 > innerHeight ? y - r.height - 12 : y + 14) + "px";
  };
  target.setAttribute("tabindex", "0");
  target.setAttribute("aria-label", [value, ...lines].join(", "));
  target.addEventListener("pointermove", e => show(e.clientX, e.clientY));
  target.addEventListener("focus", () => { const r = target.getBoundingClientRect(); show(r.left, r.bottom); });
  for (const e of ["pointerleave", "blur"]) target.addEventListener(e, () => { tip.hidden = true; });
}
addEventListener("keydown", e => { if (e.key === "Escape") tip.hidden = true; });

function table(head, rows, on = () => false) {
  return el("table", {},
    el("thead", {}, el("tr", {}, ...head.map(h => el("th", {scope: "col"}, h)))),
    el("tbody", {}, ...rows.map((r, i) => el("tr", {class: on(i) ? "on" : undefined},
      ...r.map((c, j) => j ? (c instanceof Node ? c : el("td", {}, c)) : el("th", {scope: "row"}, c))))));
}
const tile = (label, value, detail) => el("div", {class: "tile"}, el("span", {}, label), el("b", {}, value), el("small", {}, detail));
const of = r => r ? `${Logic.int(r.num)} of ${Logic.int(r.den)}` : "no data for this day";
function save(name, type, text) {
  const a = el("a", {download: name, href: URL.createObjectURL(new Blob([text], {type}))});
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 1000);
}

// ---------- historical ----------
let h;
const selection = () => ({day: $("#f-day").value, withheld: $("#f-relay").value});

function loadData() {
  h = STUDY[$("#f-data").value];
  $("#f-day").replaceChildren(el("option", {value: Logic.ALL}, `All ${h.days.length} days`),
    ...h.days.map(d => el("option", {value: d.day}, d.day + (d.complete ? "" : " (missing)"))));
  $("#f-relay").replaceChildren(el("option", {value: ""}, "None"), ...h.relays.map(r => el("option", {value: r.relay}, r.relay)));
  const real = h.label === "historical";
  $("#h-intro").textContent = real
    ? `${h.question} Real mainnet records from ${h.days[0].day} to ${h.days.at(-1).day}, UTC.`
    : "Test fixture: 400 real slots around one midnight, plus a day whose delivery file is recorded as absent. Too small to describe the market.";
  drawHistorical();
}

function drawHistorical() {
  const sel = selection(), sum = Logic.summarize(h, sel);
  $("#gap").textContent = sum.missingDays.length
    ? `No data for ${sum.missingDays.map(d => `${d.day} (${d.missing_tables.join(", ")})`).join("; ")}. ${sum.status === "missing" ? "Nothing can be computed." : "These days are left out of every number below."}` : "";
  $("#tiles").replaceChildren(
    tile("Coverage", Logic.pct(sum.coverage), sum.coverage ? of(sum.coverage) + " usable slots" : of(null)),
    tile("Largest key", Logic.pct(sum.top1), sum.top1 ? of(sum.top1) + " matched slots" : of(null)),
    tile("Three largest keys", Logic.pct(sum.top3), sum.top3 ? of(sum.top3) + " matched slots" : of(null)),
    tile("Sum of squared shares", sum.hhi ? sum.hhi.value?.toFixed(4) ?? "undefined" : "missing", "1 means a single key won everything"),
    tile("Recorded delivery value, ETH", sum.valueWei === null ? "missing" : Logic.eth(sum.valueWei), sum.wins === null ? of(null) : `recorded for ${Logic.int(sum.valuedWins)} of ${Logic.int(sum.wins)} wins`));
  drawBuilders(sum);
  drawDays(sel);
  drawRelays(sel);
  const orMissing = (rows, t) => rows.length ? t : el("p", {}, "Missing: no delivery file for this day.");
  const total = sum.statuses.reduce((t, x) => t + x.slots, 0);
  $("#slots-note").textContent = "Every 12-second slot of the period, " + (sel.withheld ? `without ${sel.withheld}.` : "with all relays.");
  $("#t-slots").replaceChildren(orMissing(sum.statuses, table(["Outcome", "Slots", "Share"], sum.statuses.map(x => [cap(words(x.status)), Logic.int(x.slots), Logic.pct({value: x.slots / total})]), i => sum.statuses[i].status === "win")));
  const rows = Logic.dispositions(h, sel.day), all = rows.reduce((t, x) => t + x.rows, 0);
  $("#t-rows").replaceChildren(orMissing(rows, table(["Outcome", "Records", "Share"], rows.map(x => [cap(words(x.reason)), Logic.int(x.rows), Logic.pct({value: x.rows / all})]), i => rows[i].reason === "win")));
}

function drawBuilders(sum) {
  if (sum.status === "missing") {
    $("#c-builders").replaceChildren(el("p", {}, "Missing: no delivery file for this day."));
    $("#t-builders").replaceChildren();
    return;
  }
  const rows = Logic.leaders(sum, 8), max = Math.max(...rows.map(r => r.wins));
  $("#c-builders").replaceChildren(el("div", {class: "bars"}, ...rows.flatMap(r => {
    const share = Logic.pct({value: r.wins / sum.wins}, 1);
    const hit = el("div", {class: r.key ? "hit" : "hit rest"}, el("div", {class: "bar"}), el("span", {}, share));
    hit.firstChild.style.width = `calc((100% - 56px) * ${r.wins / max})`;
    hover(hit, share, [`${Logic.int(r.wins)} wins`, `${Logic.eth(r.wei)} ETH recorded for ${Logic.int(r.valuedWins)}`, r.key || `${r.count} other keys`]);
    return [el("span", {class: "name"}, r.key ? Logic.shortKey(r.key) : `${r.count} other keys`), hit];
  })));
  $("#t-builders").replaceChildren(table(["Builder key", "Wins", "Share", "Recorded value, ETH", "Wins with a value"],
    sum.keys.map(k => [k.key, Logic.int(k.wins), Logic.pct({value: k.wins / sum.wins}), Logic.eth(k.wei, 4), Logic.int(k.valuedWins)])));
}

function drawDays({withheld, day}) {
  const data = h.days.map(d => ({day: d.day, sum: Logic.summarize(h, {day: d.day, withheld})}));
  const W = 480, left = 40, H = 104, band = (W - left) / data.length, width = Math.min(24, band * 0.6);
  const panels = [["top1", "Largest key"], ["coverage", "Coverage"]];
  const svg = s("svg", {viewBox: `0 0 ${W} ${panels.length * (H + 34) + 20}`, role: "group", "aria-label": "Daily largest-key share and coverage"});
  panels.forEach(([field, title], p) => {
    const top = p * (H + 34) + 26, max = field === "coverage" ? 1 : Logic.ticks(0, Math.max(0, ...data.map(d => d.sum[field]?.value ?? 0)), 3).at(-1);
    const y = v => top + H * (1 - v / max);
    svg.append(s("text", {x: 0, y: top - 14, class: "strong"}, title));
    for (const v of [0, max / 2, max]) svg.append(s("line", {x1: left, x2: W, y1: y(v), y2: y(v), class: v ? "gridline" : "base"}), s("text", {x: left - 6, y: y(v) + 4, "text-anchor": "end"}, Math.round(100 * v) + "%"));
    data.forEach((d, i) => {
      const x = left + band * i, r = d.sum[field], g = s("g", {});
      g.append(s("rect", {x, y: top, width: band, height: H, class: "target"}));
      if (!r) g.append(s("rect", {x: x + 2, y: top, width: band - 4, height: H, class: "void"}), s("text", {x: x + band / 2, y: top + H / 2, "text-anchor": "middle"}, "missing"));
      else {
        const h0 = H * r.value / max, x0 = x + (band - width) / 2, k = Math.min(4, h0);
        g.append(s("path", {class: "mark", opacity: day === Logic.ALL || day === d.day ? 1 : 0.35, d: `M${x0},${top + H}v${k - h0}q0,${-k} ${k},${-k}h${width - 2 * k}q${k},0 ${k},${k}v${h0 - k}z`}));
      }
      hover(g, Logic.pct(r), [title, of(r), d.day]);
      svg.append(g);
    });
  });
  data.forEach((d, i) => svg.append(s("text", {x: left + band * (i + 0.5), y: panels.length * (H + 34) + 12, "text-anchor": "middle"}, d.day.slice(5))));
  $("#c-days").replaceChildren(svg);
  $("#t-days").replaceChildren(table(["Day", "Usable slots", "Matched", "Coverage", "Largest key", "Three largest", "Squared shares"],
    data.map(({day: d, sum}) => [d, sum.coverage ? Logic.int(sum.coverage.den) : "missing", Logic.int(sum.wins), Logic.pct(sum.coverage), Logic.pct(sum.top1), Logic.pct(sum.top3), sum.hhi ? sum.hhi.value?.toFixed(4) ?? "undefined" : "missing"]), i => data[i].day === day));
}

function drawRelays({day, withheld}) {
  const base = Logic.summarize(h, {day});
  if (base.status === "missing") return $("#t-relays").replaceChildren(el("p", {}, "Missing: no delivery file for this day."));
  const diff = (a, b, scale = 100, digits = 2) => {
    if (a.value === null || b.value === null) return "undefined";
    const d = (scale * (a.value - b.value)).toFixed(digits);
    return Number(d) === 0 ? "0" : (d > 0 ? "+" : "−") + d.replace("-", "");
  };
  const rows = h.relays.map(({relay}) => {
    const x = Logic.summarize(h, {day, withheld: relay});
    return [relay, x.keys.length ? Logic.shortKey(x.keys[0].key) : "none", Logic.pct(x.coverage), diff(x.coverage, base.coverage), Logic.pct(x.top1), diff(x.top1, base.top1), Logic.pct(x.top3), diff(x.top3, base.top3), x.hhi.value?.toFixed(4) ?? "undefined", diff(x.hhi, base.hhi, 1, 4)];
  });
  $("#t-relays").replaceChildren(table(["Withheld", "Leading key", "Coverage", "Change", "Its share", "Change", "Three largest", "Change", "Squared shares", "Change"],
    [["None", base.keys.length ? Logic.shortKey(base.keys[0].key) : "none", Logic.pct(base.coverage), "", Logic.pct(base.top1), "", Logic.pct(base.top3), "", base.hhi.value?.toFixed(4) ?? "undefined", ""], ...rows],
    i => (i ? h.relays[i - 1].relay : "") === withheld));
}

// ---------- simulation ----------
const sim = STUDY.simulation;
const RATE = new Set(["small_builder_near_best_win_rate", "participation_rate", "allocation_efficiency", "sold_slot_rate"]);

function drawSim() {
  const outcome = $("#f-outcome").value, rows = Logic.simRows(sim, outcome), rate = RATE.has(outcome);
  const k = rate ? 100 : 1, unit = rate ? " points" : " credits";
  const num = v => v === null ? "undefined" : (v > 0 ? "+" : v < 0 ? "−" : "") + Math.abs(k * v).toFixed(2);
  const val = r => r.value === null ? "undefined" : rate ? Logic.pct(r) : r.value.toFixed(2);
  $("#sim-note").textContent = `${cap(words(outcome))}, in ${rate ? "percentage points" : "credits per slot"}. Dot: pooled difference. Line: ${sim.config.confidence_bps / 100}% bootstrap interval over ${sim.config.seeds} paired seeds.` + (outcome === sim.config.primary_outcome ? "" : " Secondary outcome: descriptive only.");
  const ends = rows.flatMap(r => r.interval ? [...r.interval, r.difference] : []).map(v => k * v);
  const t = Logic.ticks(Math.min(0, ...ends), Math.max(0, ...ends)), W = Math.max(520, $("#c-sim").clientWidth), left = 150, right = 70, rowH = 34;
  const x = v => left + (W - left - right) * (v - t[0]) / (t.at(-1) - t[0]);
  const H = rows.length * rowH, svg = s("svg", {viewBox: `0 0 ${W} ${H + 26}`, style: `min-width:${W}px`, role: "group", "aria-label": "Difference by scenario"});
  const places = Math.max(0, -Math.floor(Math.log10(t[1] - t[0]) + 1e-9));
  for (const v of t) svg.append(s("line", {x1: x(v), x2: x(v), y1: 0, y2: H, class: v === 0 ? "base" : "gridline"}), s("text", {x: x(v), y: H + 18, "text-anchor": "middle"}, v.toFixed(places).replace("-", "−")));
  rows.forEach((r, i) => {
    const y = rowH * (i + 0.5), g = s("g", {}, s("rect", {x: 0, y: rowH * i, width: W, height: rowH, class: "target"}), s("text", {x: 0, y: y + 4, class: "strong"}, cap(words(r.name))));
    if (r.interval) g.append(s("line", {x1: x(k * r.interval[0]), x2: x(k * r.interval[1]), y1: y, y2: y, class: "range"}), s("circle", {cx: x(k * r.difference), cy: y, r: 5, class: "dot"}), s("text", {x: W, y: y + 4, "text-anchor": "end", class: "strong"}, num(r.difference)));
    else g.append(s("text", {x: left, y: y + 4}, "undefined"));
    hover(g, num(r.difference) + unit, [r.interval ? `interval ${num(r.interval[0])} to ${num(r.interval[1])}` : "no interval", `first price ${val(r.first)}, second price ${val(r.second)}`, r.description]);
    svg.append(g);
  });
  $("#c-sim").replaceChildren(svg);
  $("#t-sim").replaceChildren(table(["Scenario", "First price", "Second price", "Difference", "Interval", "What changes"],
    rows.map(r => [cap(words(r.name)), val(r.first), val(r.second), num(r.difference), r.interval ? `${num(r.interval[0])} to ${num(r.interval[1])}` : "undefined", el("td", {class: "text"}, r.description)]), i => rows[i].primary));
}

function startSim() {
  $("#f-outcome").replaceChildren(...sim.scenarios[0].comparisons.map(c => el("option", {value: c.outcome}, cap(words(c.outcome)) + (c.outcome === sim.config.primary_outcome ? " (primary)" : ""))));
  const p = Logic.simRows(sim, sim.config.primary_outcome).find(r => r.primary), pts = v => (100 * v).toFixed(2).replace("-", "−");
  const near = `${sim.config.small_builder}’s value was at least ${sim.config.near_best_bps / 100}% of the best`;
  $("#sim-tiles").replaceChildren(
    tile("First price, win rate when near best", Logic.pct(p.first), of(p.first) + " slots"),
    tile("Second price, win rate when near best", Logic.pct(p.second), of(p.second) + " slots"),
    tile("Primary comparison, points", p.interval ? pts(p.difference) : "undefined", p.interval ? `interval ${pts(p.interval[0])} to ${pts(p.interval[1])}. Slots where ${near}, absences included.` : ""));
  $("#hypotheses").replaceChildren(...sim.config.hypotheses.map(t => el("li", {}, t)));
  drawSim();
}

// ---------- page ----------
const tabs = [...document.querySelectorAll("[role=tab]")];
function openTab(t) {
  for (const x of tabs) {
    const on = x === t;
    x.setAttribute("aria-selected", on);
    x.tabIndex = on ? 0 : -1;
    $("#" + x.getAttribute("aria-controls")).hidden = !on;
  }
  drawSim(); // wait until the chart is visible to measure its width
}
tabs.forEach((t, i) => {
  t.addEventListener("click", () => openTab(t));
  t.addEventListener("keydown", e => {
    if (e.key === "ArrowRight" || e.key === "ArrowLeft") { const n = tabs[(i + 1) % tabs.length]; openTab(n); n.focus(); }
  });
});
$("#f-data").addEventListener("change", loadData);
$("#f-day").addEventListener("change", drawHistorical);
$("#f-relay").addEventListener("change", drawHistorical);
$("#f-outcome").addEventListener("change", drawSim);
addEventListener("resize", drawSim);
for (const f of document.forms) f.addEventListener("submit", e => e.preventDefault());
$("#x-csv").addEventListener("click", () => {
  const {day, withheld} = selection();
  save(`auctions-${h.label}-${day}-${withheld ? "without-" + withheld.replace(/\W+/g, "-") : "all-relays"}.csv`, "text/csv", Logic.csv(Logic.exportRows(h, {day, withheld})));
});
$("#x-json").addEventListener("click", () => save(`auctions-${h.label}.json`, "application/json", JSON.stringify(h, null, 2)));
$("#x-sim").addEventListener("click", () => save("auctions-simulation.csv", "text/csv", Logic.csv(Logic.exportSim(sim))));

const real = STUDY.real, bids = real.partitions.find(p => p.status === "excluded");
const blind = real.relays.filter(r => r.with_recorded_value < r.observations).map(r => `${r.relay} (${Logic.int(r.with_recorded_value)} of ${Logic.int(r.observations)} records have one)`);
$("#limits").replaceChildren(...[
  "Keys are not companies. No grouping of keys into operators is applied, so real concentration can be higher.",
  "A slot without an observed delivery may have been built locally or sold through a relay outside this dataset. The data cannot tell which.",
  blind.length ? `Some delivery values were never recorded: ${blind.join(", ")}. ETH totals leave those wins out.` : null,
  bids ? `${bids.table} was not downloaded: ${bids.reason}.` : null,
  "Builder costs, profits and unobserved MEV are unknown. Concentration alone is no evidence of collusion."
].filter(Boolean).map(t => el("li", {}, t)));
$("#source").textContent = `Source: ${real.licence.attribution}. ${real.licence.source}`;
loadData();
startSim();
