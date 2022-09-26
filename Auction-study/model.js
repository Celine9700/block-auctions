"use strict";

// Each pair is [private value, bid]. Both are made-up amounts in whole credits.
const builders = ["Aster", "Birch", "Cove"];
const slots = [
  [[104,96], [120,114], [95,88]],
  [[138,115], [121,114], [91,79]],
  [[112,108], [128,109], [106,94]],
  [[94,78], [108,98], [130,124]],
  [[112,99], [119,109], [91,87]],
  [[155,147], [139,124], [146,111]],
  [[130,108], [143,128], [100,92]],
  [[134,119], [120,115], [137,119]]
];

function evaluate(limited = false) {
  const wins = [0, 0, 0];
  const rounds = slots.map((slot, i) => {
    const bids = slot.map(([value, bid], id) => ({
      id, value, bid: limited && id === 1 && i % 2 === 0 ? null : bid
    }));
    const ranked = bids.filter(b => b.bid !== null)
      .sort((a,b) => b.bid - a.bid || a.id - b.id);
    const [winner, runnerUp] = ranked;
    wins[winner.id]++;
    return {
      bids, winner: winner.id, first: winner.bid, second: runnerUp.bid,
      realized: winner.value, best: Math.max(...bids.map(b => b.value))
    };
  });
  const sum = key => rounds.reduce((s,r) => s + r[key], 0);
  return {
    wins, rounds, first: sum("first"), second: sum("second"),
    realized: sum("realized"), best: sum("best"),
    efficiency: sum("realized") / sum("best"), top: Math.max(...wins) / rounds.length
  };
}

if (typeof module !== "undefined") module.exports = {evaluate};
