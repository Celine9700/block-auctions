"use strict";
const test = require("node:test");
const assert = require("node:assert/strict");
const fs = require("node:fs");
const path = require("node:path");
const vm = require("node:vm");
const L = require("./logic.js");

// Load the data scripts the way a browser does.
const ctx = vm.createContext({});
for (const f of ["slice.js", "real.js", "simulation.js"]) vm.runInContext(fs.readFileSync(path.join(__dirname, "data", f), "utf8"), ctx);
const {slice, real, simulation} = JSON.parse(vm.runInContext("JSON.stringify(STUDY)", ctx));

test("P7-06 filtered totals equal the report for every day and every withheld relay", () => {
  for (const h of [slice, real]) {
    assert.ok(h.concentration.length >= 10);
    for (const c of h.concentration) {
      const s = L.summarize(h, {day: c.period, withheld: c.withheld});
      for (const k of ["coverage", "top1", "top3", "hhi"])
        assert.deepEqual([String(s[k].num), String(s[k].den)], [c[k].num, c[k].den], `${k} ${c.period} ${c.withheld}`);
      assert.equal(s.valueWei.toString(), c.value_wei);
      assert.equal(s.valuedWins, c.valued_wins);
      assert.equal(L.leaders(s, 8).reduce((t, k) => t + k.wins, 0), s.wins);
    }
  }
});

test("P7-06 a missing day is missing, never zero", () => {
  const gap = slice.days.find(d => !d.complete).day;
  const s = L.summarize(slice, {day: gap});
  assert.equal(s.status, "missing");
  assert.equal(s.wins, null);
  assert.equal(L.pct(s.coverage), "missing");
  assert.equal(L.int(s.wins), "missing");
  assert.equal(L.summarize(slice).status, "partial");
  const rows = L.exportRows(slice, {day: gap});
  assert.equal(rows.length, 2);
  assert.deepEqual(rows[1].slice(3), Array(6).fill("missing"));
  assert.throws(() => L.summarize(slice, {day: "1999-01-01"}));
});

test("P7-06 exports carry denominators and add up to the filtered view", () => {
  const relay = real.relays[0].relay;
  const [head, ...rows] = L.exportRows(real, {withheld: relay});
  const col = n => head.indexOf(n);
  const s = L.summarize(real, {withheld: relay});
  assert.equal(rows.reduce((t, r) => t + r[col("wins")], 0), s.wins);
  assert.equal(rows.reduce((t, r) => t + BigInt(r[col("recorded_value_wei")]), 0n), s.valueWei);
  const perDay = new Map(rows.map(r => [r[col("day")], r[col("usable_slots")]]));
  assert.equal([...perDay.values()].reduce((a, b) => a + b, 0), s.coverage.den);
  assert.equal(L.csv([["a,b", 'c"d', null]]), '"a,b","c""d",\n');
});

test("P7-06 amounts never pass through a float", () => {
  assert.equal(L.eth("25000000000000000001", 18), "25.000000000000000001");
  assert.equal(L.eth("999999999999999999", 2), "0.99");
  assert.equal(L.eth("1234567000000000000000000"), "1,234,567.00");
  assert.equal(L.pct({num: 0, den: 0, value: null}), "undefined");
});

test("P7-06 the simulation view keeps the declared primary comparison and its interval", () => {
  const rows = L.simRows(simulation, simulation.config.primary_outcome);
  assert.deepEqual(rows.filter(r => r.primary).map(r => r.name), [simulation.config.primary_scenario]);
  for (const r of rows) {
    assert.equal(r.first.den, r.second.den);
    assert.ok(r.interval[0] <= r.difference && r.difference <= r.interval[1]);
  }
  assert.equal(L.exportSim(simulation).length, 1 + 5 * simulation.scenarios.length);
  assert.throws(() => L.simRows(simulation, "nope"));
});

test("P7-06 axis ticks cover the data and include zero", () => {
  for (const [lo, hi] of [[-0.2, -0.05], [0.01, 0.4], [-3, 70], [0, 0]]) {
    const t = L.ticks(lo, hi);
    assert.ok(t[0] <= Math.min(lo, 0) + 1e-9 && t.at(-1) >= hi - 1e-9 && t.some(x => x === 0), `${lo} ${hi} ${t}`);
  }
});
