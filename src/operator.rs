//! Port of `Protocol-incentives/model.py`. One operator can work reliably, put in less effort
//! or sit out. All amounts use exact fractions of fictional units.
use anyhow::{ensure, Context, Result};
use std::{cmp::Ordering, fmt};

fn gcd(a: i128, b: i128) -> i128 {
    if b == 0 {
        a.abs()
    } else {
        gcd(b, a % b)
    }
}

/// A reduced fraction with a positive denominator. Return an error on overflow.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Frac(i128, i128);

impl Frac {
    pub const ZERO: Frac = Frac(0, 1);
    pub const ONE: Frac = Frac(1, 1);

    pub fn new(n: i128, d: i128) -> Result<Self> {
        ensure!(d != 0, "zero denominator");
        let g = gcd(n, d) * d.signum();
        Ok(Frac(n / g, d / g))
    }
    pub fn try_add(self, o: Frac) -> Result<Frac> {
        let g = gcd(self.1, o.1);
        let n = self.0.checked_mul(o.1 / g).zip(o.0.checked_mul(self.1 / g)).and_then(|(a, b)| a.checked_add(b));
        Frac::new(n.context("fraction overflow")?, self.1.checked_mul(o.1 / g).context("fraction overflow")?)
    }
    pub fn try_mul(self, o: Frac) -> Result<Frac> {
        let (a, b) = (Frac::new(self.0, o.1)?, Frac::new(o.0, self.1)?);
        Frac::new(a.0.checked_mul(b.0).context("fraction overflow")?, a.1.checked_mul(b.1).context("fraction overflow")?)
    }
    pub fn try_sub(self, o: Frac) -> Result<Frac> {
        self.try_add(Frac(-o.0, o.1))
    }
    fn compare(self, o: Frac) -> Result<Ordering> {
        Ok(self.try_sub(o)?.0.cmp(&0))
    }
}

impl fmt::Display for Frac {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}/{}", self.0, self.1)
    }
}

/// Chance of finding at least one of `m` missing items in a sample of `k` out of `n`.
pub fn detection(n: u32, m: u32, k: u32) -> Result<Frac> {
    ensure!(n >= 1 && m <= n && k <= n, "require n >= 1 and both m and k between 0 and n");
    let mut miss = Frac::ONE; // product over draws of P(no missing item | none so far)
    for i in 0..k {
        miss = miss.try_mul(Frac::new(i128::from(n - m) - i128::from(i), i128::from(n - i))?)?;
        if miss == Frac::ZERO {
            break;
        }
    }
    Frac::ONE.try_sub(miss)
}

#[derive(PartialEq, Debug)]
pub struct Decision {
    pub reliable: Frac,
    pub low: Frac,
    /// List tied choices in order of reliable effort, low effort and abstention.
    pub choices: Vec<&'static str>,
    pub participation: &'static str,
}

fn decision(reliable: Frac, low: Frac) -> Result<Decision> {
    let all = [("reliable", reliable), ("low", low), ("abstain", Frac::ZERO)];
    let mut best = Frac::ZERO;
    for (_, v) in all {
        if v.compare(best)? == Ordering::Greater {
            best = v;
        }
    }
    let choices: Vec<_> = all.iter().filter(|(_, v)| *v == best).map(|(n, _)| *n).collect();
    let participation = match (choices.as_slice(), choices.contains(&"abstain")) {
        (["abstain"], _) => "no",
        (_, true) => "optional",
        _ => "yes",
    };
    Ok(Decision { reliable, low, choices, participation })
}

pub struct Params {
    pub n: u32,
    pub m: u32,
    pub k: u32,
    pub reward: Frac,
    pub loss: Frac,
    pub cost: Frac,
    pub false_alarm: Frac,
}

/// (fixed payment, monitored payment)
pub fn compare(p: &Params) -> Result<(Decision, Decision)> {
    let q = detection(p.n, p.m, p.k)?;
    let f = p.false_alarm;
    ensure!([p.reward, p.loss, p.cost, f].iter().all(|x| x.0 >= 0), "reward, loss, cost and false alarm rate must be nonnegative");
    ensure!(f.compare(Frac::ONE)? != Ordering::Greater, "false alarm rate must be at most 1");
    let net = p.reward.try_sub(p.cost)?;
    let flagged = q.try_add(Frac::ONE.try_sub(q)?.try_mul(f)?)?;
    Ok((decision(net, p.reward)?, decision(net.try_sub(p.loss.try_mul(f)?)?, p.reward.try_sub(p.loss.try_mul(flagged)?)?)?))
}
