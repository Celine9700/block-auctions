# Project 7 · Block auction lab

Open [index.html](index.html) in a browser with [model.js](model.js) in the same folder. Both files work offline. Select **Birch skips odd slots** to compare the same eight fictional slots under reduced participation. All values and bids are fixed inputs in model.js.

| Scenario | Wins for Aster / Birch / Cove | Top share | First-price credits | Second-price credits | Winning value / best eligible value |
|---|---|---:|---:|---:|---:|
| All bid | 3 / 4 / 1 | 50% | 965 | 866 | 1067 / 1070 |
| Birch skips four bids | 7 / 0 / 1 | 87.5% | 916 | 816 | 1015 / 1070 |

The highest submitted bid wins. Equal bids follow alphabetical order. The proposer receives the highest or second-highest bid under the corresponding payment rule. All three builders remain eligible even when Birch skips a bid. Efficiency is total winner value divided by the sum of the highest eligible values for the eight slots. This keeps the benchmark fixed across scenarios.

These are deliberately constructed examples. Repricing the same bids illustrates arithmetic. Studying incentives would require modeling how bidders respond to the rules. Historical Ethereum observations, builder profits, causal inference and the full research study remain outside this starter.

Run the four tests from the portfolio root with Node.js 22.

```powershell
node --test Auction-study/model.test.js
```
