"use strict";
// Use integers for counts and strings or BigInt for wei. A float can lose the last few wei.
(function (root) {
  const ALL = "ALL";
  const NOT_USABLE = ["no_canonical_row", "conflicting_canonical_rows", "no_execution_payload_hash"];

  const ratio = (num, den) => ({num, den, value: den === 0 ? null : num / den});

  /** Summarize one period. Pass "" for withheld to include every relay. */
  function summarize(h, {day = ALL, withheld = ""} = {}) {
    const inPeriod = d => day === ALL || d === day;
    const days = h.days.filter(d => inPeriod(d.day));
    if (!days.length) throw new Error(`unknown day ${day}`);
    const missingDays = days.filter(d => !d.complete);
    if (missingDays.length === days.length) {
      return {status: "missing", missingDays, keys: [], coverage: null, top1: null, top3: null, hhi: null, wins: null, valuedWins: null, valueWei: null, statuses: []};
    }
    const statuses = new Map();
    for (const s of h.slots) {
      if (s.withheld === withheld && inPeriod(s.day) && s.status !== "partition_missing")
        statuses.set(s.status, (statuses.get(s.status) || 0) + s.slots);
    }
    let usable = 0;
    for (const [s, n] of statuses) if (!NOT_USABLE.includes(s)) usable += n;
    const byKey = new Map();
    for (const b of h.builders) {
      if (b.withheld !== withheld || !inPeriod(b.day)) continue;
      const k = byKey.get(b.key) || {key: h.keys[b.key], wins: 0, valuedWins: 0, wei: 0n};
      byKey.set(b.key, {...k, wins: k.wins + b.wins, valuedWins: k.valuedWins + b.valued_wins, wei: k.wei + BigInt(b.value_wei)});
    }
    const keys = [...byKey.values()].sort((a, b) => b.wins - a.wins || (a.key < b.key ? -1 : 1));
    const sum = f => keys.reduce((t, k) => t + f(k), 0);
    const wins = sum(k => k.wins);
    const top = n => keys.slice(0, n).reduce((t, k) => t + k.wins, 0);
    return {
      status: missingDays.length ? "partial" : "complete", missingDays, keys, wins,
      coverage: ratio(wins, usable), top1: ratio(top(1), wins), top3: ratio(top(3), wins),
      hhi: ratio(sum(k => k.wins ** 2), wins ** 2),
      valuedWins: sum(k => k.valuedWins), valueWei: keys.reduce((t, k) => t + k.wei, 0n),
      statuses: [...statuses].map(([status, slots]) => ({status, slots})).sort((a, b) => b.slots - a.slots)
    };
  }

  /** Show the top `n` keys by wins and group the rest so the shares still add up. */
  function leaders(summary, n) {
    const rest = summary.keys.slice(n);
    const rows = summary.keys.slice(0, n).map(k => ({...k, count: 1}));
    if (rest.length) rows.push({
      key: null, count: rest.length, wins: rest.reduce((t, k) => t + k.wins, 0),
      valuedWins: rest.reduce((t, k) => t + k.valuedWins, 0), wei: rest.reduce((t, k) => t + k.wei, 0n)
    });
    return rows;
  }

  function dispositions(h, day = ALL) {
    const t = new Map();
    for (const d of h.dispositions) if (day === ALL || d.day === day) t.set(d.reason, (t.get(d.reason) || 0) + d.rows);
    return [...t].map(([reason, rows]) => ({reason, rows})).sort((a, b) => b.rows - a.rows);
  }

  const group = s => s.replace(/\B(?=(\d{3})+$)/g, ",");
  const int = n => n === null ? "missing" : group(String(n));
  const pct = (r, digits = 2) => !r ? "missing" : r.value === null ? "undefined" : (100 * r.value).toFixed(digits) + "%";
  /** Convert wei to ETH with BigInt. Truncate to `digits` decimal places. */
  function eth(wei, digits = 2) {
    const v = BigInt(wei), neg = v < 0n, a = neg ? -v : v, one = 10n ** 18n;
    const frac = String(a % one).padStart(18, "0").slice(0, digits);
    return (neg ? "-" : "") + group(String(a / one)) + (digits ? "." + frac : "");
  }
  const shortKey = k => k.slice(0, 10) + "…" + k.slice(-4);

  function csv(rows) {
    const cell = v => {
      const s = String(v ?? "");
      return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s;
    };
    return rows.map(r => r.map(cell).join(",")).join("\n") + "\n";
  }

  /** Export the filtered rows with their denominators. Keep a row for each missing day. */
  function exportRows(h, sel = {}) {
    const day = sel.day || ALL, withheld = sel.withheld || "";
    const head = ["data_label", "day", "withheld_relay", "builder_key", "wins", "matched_slots", "usable_slots", "wins_with_recorded_value", "recorded_value_wei"];
    const out = [head];
    for (const d of h.days.filter(x => day === ALL || x.day === day)) {
      const s = summarize(h, {day: d.day, withheld});
      const id = [h.label, d.day, withheld || "(none)"];
      if (s.status === "missing") out.push([...id, ...Array(6).fill("missing")]);
      else for (const k of s.keys) out.push([...id, k.key, k.wins, s.wins, s.coverage.den, k.valuedWins, k.wei.toString()]);
    }
    return out;
  }

  /** One row per scenario for one outcome of the simulation. */
  function simRows(sim, outcome) {
    return sim.scenarios.map(s => {
      const c = s.comparisons.find(x => x.outcome === outcome);
      if (!c) throw new Error(`unknown outcome ${outcome}`);
      return {name: s.name, description: s.description, first: c.first_price, second: c.second_price, difference: c.difference, interval: c.interval, primary: s.name === sim.config.primary_scenario && outcome === sim.config.primary_outcome};
    });
  }

  function exportSim(sim) {
    const out = [["data_label", "scenario", "outcome", "first_price_num", "first_price_den", "second_price_num", "second_price_den", "difference", "interval_low", "interval_high", "primary"]];
    for (const o of sim.scenarios[0].comparisons.map(c => c.outcome))
      for (const r of simRows(sim, o))
        out.push([sim.label, r.name, o, r.first.num, r.first.den, r.second.num, r.second.den, r.difference ?? "undefined", r.interval?.[0] ?? "undefined", r.interval?.[1] ?? "undefined", r.primary]);
    return out;
  }

  /** Pick round tick marks that cover [lo, hi] and include zero. */
  function ticks(lo, hi, want = 5) {
    lo = Math.min(lo, 0); hi = Math.max(hi, 0);
    if (hi === lo) hi = lo + 1;
    const raw = (hi - lo) / want, mag = 10 ** Math.floor(Math.log10(raw));
    const step = [1, 2, 5, 10].map(m => m * mag).find(s => s >= raw);
    const out = [];
    for (let i = Math.floor(lo / step + 1e-9); i <= Math.ceil(hi / step - 1e-9); i++) out.push(i * step);
    return out;
  }

  const api = {ALL, summarize, leaders, dispositions, int, pct, eth, shortKey, csv, exportRows, simRows, exportSim, ticks};
  if (typeof module !== "undefined") module.exports = api;
  else root.Logic = api;
})(globalThis);
