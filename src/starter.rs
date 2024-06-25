//! Port of `Auction-study/model.js` with eight fictional slots and bids in whole credits.
use serde::{Deserialize, Serialize};

pub const BUILDERS: [&str; 3] = ["Aster", "Birch", "Cove"];
/// (private value, submitted bid)
const SLOTS: [[(u64, u64); 3]; 8] = [
    [(104, 96), (120, 114), (95, 88)],
    [(138, 115), (121, 114), (91, 79)],
    [(112, 108), (128, 109), (106, 94)],
    [(94, 78), (108, 98), (130, 124)],
    [(112, 99), (119, 109), (91, 87)],
    [(155, 147), (139, 124), (146, 111)],
    [(130, 108), (143, 128), (100, 92)],
    [(134, 119), (120, 115), (137, 119)],
];

#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct Bid {
    pub id: usize,
    pub value: u64,
    pub bid: Option<u64>,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct Round {
    pub bids: Vec<Bid>,
    pub winner: usize,
    pub first: u64,
    pub second: u64,
    pub realized: u64,
    pub best: u64,
}

#[derive(Serialize, Deserialize, PartialEq, Debug)]
pub struct Totals {
    pub wins: [u64; 3],
    pub rounds: Vec<Round>,
    pub first: u64,
    pub second: u64,
    pub realized: u64,
    pub best: u64,
}

/// Rank bids to find the winner and runner-up. Break ties alphabetically by builder index.
pub fn top_two(bids: &[Option<u64>]) -> (Option<usize>, Option<usize>) {
    let mut order: Vec<usize> = (0..bids.len()).filter(|i| bids[*i].is_some()).collect();
    order.sort_by_key(|i| (std::cmp::Reverse(bids[*i]), *i));
    (order.first().copied(), order.get(1).copied())
}

/// When `limited` is true, Birch skips slots 1, 3, 5 and 7.
pub fn evaluate(limited: bool) -> Totals {
    let mut wins = [0; 3];
    let rounds: Vec<Round> = SLOTS
        .iter()
        .enumerate()
        .map(|(i, slot)| {
            let bids: Vec<Option<u64>> = (0..3).map(|b| (!(limited && b == 1 && i % 2 == 0)).then_some(slot[b].1)).collect();
            let (Some(w), Some(second)) = top_two(&bids) else { unreachable!("at least two builders bid in every fixture slot") };
            wins[w] += 1;
            Round {
                winner: w,
                first: slot[w].1,
                second: slot[second].1,
                realized: slot[w].0,
                best: slot.iter().map(|x| x.0).max().unwrap_or(0),
                bids: (0..3).map(|id| Bid { id, value: slot[id].0, bid: bids[id] }).collect(),
            }
        })
        .collect();
    let sum = |f: fn(&Round) -> u64| rounds.iter().map(f).sum();
    Totals { wins, first: sum(|r| r.first), second: sum(|r| r.second), realized: sum(|r| r.realized), best: sum(|r| r.best), rounds }
}
