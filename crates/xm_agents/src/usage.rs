//! How much of its context a session uses and what it cost, as the agent said it last.
//!
//! It is of the whole session and not of a prompt. Some agents say both only at the end of a
//! prompt, and how full the context is alone while they work: the cost stays as it was then. What
//! cannot be true is not kept, and nothing is reckoned in its place.

use serde_json::Value;

/// More tokens than any context has, and more money than any session costs.
const MOST: u64 = 1_000_000_000_000;
/// How long the name of a currency can be: `credits` is one too.
const CURRENCY_LENGTH: usize = 12;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Usage {
    /// The tokens in the context, and how many it has room for: zero if that is not known. There
    /// can be more than there is room for.
    pub context: Option<(u64, u64)>,
    /// All that the session cost so far.
    pub cost: Option<Cost>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Cost {
    /// Not negative.
    pub amount: f64,
    /// A few letters, as `USD`.
    pub currency: String,
}

impl Cost {
    fn read(said: &Value) -> Option<Self> {
        let amount = said["amount"].as_f64()?;
        let currency = said["currency"].as_str()?;
        let is_currency = (1..=CURRENCY_LENGTH).contains(&currency.len())
            && currency.bytes().all(|it| it.is_ascii_alphabetic());
        let is_one = is_currency && (0.0..=MOST as f64).contains(&amount);
        is_one.then(|| Self {
            // There is a zero that is negative.
            amount: amount.abs(),
            currency: currency.into(),
        })
    }
}

impl Usage {
    /// Takes an update of the agent's, if it is of this. Returns whether something is another now.
    pub(crate) fn hear(&mut self, update: &Value) -> Option<bool> {
        if update["sessionUpdate"] != "usage_update" {
            return None;
        }
        let tokens = |name: &str| update[name].as_u64().filter(|it| *it <= MOST);
        let cost = &update["cost"];
        let now = Self {
            // What was said before is not so any more, also if this makes no sense.
            context: tokens("used").zip(tokens("size")),
            cost: match cost.is_null() {
                true => self.cost.clone(),
                false => Cost::read(cost),
            },
        };
        let is_other = now != *self;
        *self = now;
        Some(is_other)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn what_is_said_last_counts_and_what_makes_no_sense_does_not() {
        let mut usage = Usage::default();
        let mut hear = |said: Value| {
            let mut update = said;
            update["sessionUpdate"] = "usage_update".into();
            let is_other = usage.hear(&update).unwrap();
            let cost = usage.cost.as_ref();
            let cost = cost.map(|it| format!("{} {}", it.amount, it.currency));
            (is_other, usage.context, cost.unwrap_or_default())
        };
        let usd = |amount: f64| json!({"amount": amount, "currency": "USD"});
        let first = json!({"used": 10, "size": 100, "cost": usd(0.5)});
        assert_eq!(
            hear(first.clone()),
            (true, Some((10, 100)), "0.5 USD".into())
        );
        assert!(!hear(first).0, "the same again");
        // The cost is not said each time.
        let more = json!({"used": 20, "size": 100});
        assert_eq!(hear(more), (true, Some((20, 100)), "0.5 USD".into()));
        let more = json!({"used": 120, "size": 0, "cost": null});
        assert_eq!(hear(more), (true, Some((120, 0)), "0.5 USD".into()));
        // Not a number, or one that cannot be.
        let wrong = [
            json!(-1),
            json!("9"),
            json!(1.5),
            json!(null),
            json!(u64::MAX),
        ];
        for wrong in wrong {
            hear(json!({"used": 10, "size": 100}));
            assert_eq!(hear(json!({"used": wrong, "size": 100})).1, None);
            hear(json!({"used": 10, "size": 100}));
            assert_eq!(hear(json!({"used": 10, "size": wrong})).1, None);
        }
        let named = |currency: &str| json!({"amount": 1, "currency": currency});
        let wrong = [
            usd(-0.1),
            usd(1e300),
            json!({"amount": "1", "currency": "USD"}),
            json!({"amount": 1}),
            json!(1),
            named(""),
            named("US\u{202e}D"),
            named("USD 5"),
            named("a very long currency"),
        ];
        for wrong in wrong {
            hear(json!({"used": 1, "size": 2, "cost": usd(-0.0)}));
            let said = hear(json!({"used": 1, "size": 2, "cost": wrong}));
            assert_eq!(said, (true, Some((1, 2)), String::new()));
        }
        assert_eq!(
            hear(json!({"used": 1, "size": 2, "cost": usd(-0.0)})).2,
            "0 USD"
        );
        let other = json!({"sessionUpdate": "plan", "used": 1, "size": 2});
        assert_eq!(usage.hear(&other), None);
    }
}
