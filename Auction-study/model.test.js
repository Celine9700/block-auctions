const test = require("node:test");
const assert = require("node:assert/strict");
const {evaluate} = require("./model.js");

test("all participants, independently calculated totals", () => {
  const r = evaluate();
  assert.deepEqual(r.wins, [3,4,1]);
  assert.equal(r.top, 4/8);
  assert.deepEqual([r.first, r.second], [965, 866]);
  assert.equal(r.efficiency, 1067/1070);
});

test("four missed bids increase concentration and lower realized value", () => {
  const r = evaluate(true);
  assert.deepEqual(r.wins, [7,0,1]);
  assert.equal(r.top, 7/8);
  assert.deepEqual([r.first, r.second], [916, 816]);
  assert.equal(r.efficiency, 1015/1070);
  assert.equal(r.best, evaluate().best);
});

test("participation only changes Birch bids in odd slots", () => {
  const baseline = evaluate();
  evaluate(true).rounds.forEach((r, i) => {
    const ref = baseline.rounds[i];
    if (i % 2 === 1) assert.deepEqual(r, ref);
    else {
      assert.deepEqual(r.bids[1], {...ref.bids[1], bid: null});
      for (const j of [0,2]) assert.deepEqual(r.bids[j], ref.bids[j]);
    }
  });
});

test("equal top bids use fixed builder order and retain runner-up price", () => {
  const tied = evaluate().rounds[7];
  assert.equal(tied.winner, 0);
  assert.equal(tied.first, 119);
  assert.equal(tied.second, 119);
  assert.equal(tied.realized, 134);
  assert.equal(tied.best, 137);
});
