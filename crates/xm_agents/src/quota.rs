//! How much of what the account of the user allows is used, as the agent says it (`quota/status`,
//! which is in the unstable part of version 1 of the protocol).
//!
//! It is of the account and so of the whole connection, not of a session. The agent says all of it
//! each time, and it is of the moment when it was said. What makes no sense is left out, and what
//! was not measured is not reckoned. Once the user is signed out or in, or the account is another,
//! what was said before is gone and the agent is asked again.
//!
//! It is private: it is only held here, and what is printed of it has no number and no name.

use std::fmt;

use jiff::{Span, Timestamp};
use serde_json::Value;
use xm_process::rpc::{RequestError, ResponseError};

use crate::sessions::SessionKey;

/// The code a prompt is refused with when nothing is left.
pub const QUOTA_EXCEEDED: i64 = -32003;

/// The capability of an agent that can be asked.
pub(crate) const CAPABILITY: &str = "quota";

/// How many limits are kept: no account has as many.
const MOST: usize = 20;
/// How much is kept of a name, in letters.
const NAME_LENGTH: usize = 200;
/// More than any percentage that says something, and than any window, in minutes: a year.
const MOST_PERCENT: f64 = 1000.0;
const MOST_MINUTES: i64 = 366 * 24 * 60;

/// How near its end a limit is, if the agent says so.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LimitStatus {
    Ok,
    Near,
    Reached,
}

/// Something that is counted for the account, as what is used in five hours.
#[derive(Clone, PartialEq)]
pub struct Limit {
    /// The names of the agent: of what the account has, and of this limit of it.
    pub names: Vec<String>,
    /// How much of it is used, in hundredths. It can be more than all.
    pub used: Option<f64>,
    pub status: Option<LimitStatus>,
    /// How long it counts for, in minutes.
    pub window: Option<i64>,
    /// When it is new again.
    pub resets: Option<Timestamp>,
}

/// What the agent said at once.
#[derive(Clone, PartialEq)]
pub struct Quota {
    pub limits: Vec<Limit>,
    /// Whether there are more, which were left out.
    pub has_more: bool,
    pub said_at: Timestamp,
}

impl fmt::Debug for Quota {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Quota")
    }
}

/// When a prompt that was refused can be sent again, if the agent says it.
#[derive(Clone, Copy)]
pub(crate) struct Refusal(Option<Timestamp>);

impl fmt::Debug for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Refusal")
    }
}

fn time(said: &Value) -> Option<Timestamp> {
    said.as_str().filter(|it| it.len() < 64)?.parse().ok()
}

/// A duration as `PT5H` or `P7D`, in minutes. Months are of no one length.
fn minutes(said: &Value) -> Option<i64> {
    let span: Span = said.as_str().filter(|it| it.len() < 64)?.parse().ok()?;
    if span.get_years() != 0 || span.get_months() != 0 {
        return None;
    }
    let days = i64::from(span.get_weeks()) * 7 + i64::from(span.get_days());
    let hours = days * 24 + i64::from(span.get_hours());
    let minutes = hours * 60 + span.get_minutes();
    (1..=MOST_MINUTES).contains(&minutes).then_some(minutes)
}

fn name(said: &Value) -> Option<String> {
    let start: String = said.as_str()?.trim().chars().take(NAME_LENGTH).collect();
    (!start.is_empty()).then_some(start)
}

impl Limit {
    fn read(pool: &Value, meter: &Value) -> Option<Self> {
        let used = meter["usedPercent"].as_f64();
        let limit = Self {
            names: [&pool["label"], &meter["label"]]
                .into_iter()
                .filter_map(name)
                .collect(),
            used: used.filter(|it| (0.0..=MOST_PERCENT).contains(it)),
            status: match meter["status"].as_str() {
                Some("ok") => Some(LimitStatus::Ok),
                Some("warning") => Some(LimitStatus::Near),
                Some("exceeded") => Some(LimitStatus::Reached),
                _ => None,
            },
            window: minutes(&meter["window"]),
            resets: time(&meter["resetsAt"]),
        };
        // One that does not say how much is used says nothing here, as a balance of money.
        (limit.used.is_some() || limit.status.is_some()).then_some(limit)
    }
}

impl Quota {
    /// Reads the answer to `quota/status`, or its update.
    pub(crate) fn read(said: &Value) -> Self {
        let pools = said["pools"].as_array().into_iter().flatten();
        let mut limits = pools.flat_map(|pool| {
            let meters = pool["meters"].as_array().into_iter().flatten();
            meters.filter_map(move |meter| Limit::read(pool, meter))
        });
        Self {
            limits: limits.by_ref().take(MOST).collect(),
            has_more: limits.next().is_some(),
            said_at: Timestamp::now(),
        }
    }
}

/// Takes out of the refusal of a prompt what it says of the quota.
pub(crate) fn take_refusal<T>(answer: &mut Result<T, RequestError>) -> Option<Refusal> {
    match answer {
        Err(RequestError::Response(ResponseError {
            code: QUOTA_EXCEEDED,
            data,
            ..
        })) => Some(Refusal(time(&data.take().unwrap_or_default()["resetsAt"]))),
        _ => None,
    }
}

/// What is known of it on a connection.
#[derive(Default)]
pub(crate) struct Known {
    said: Option<Quota>,
    /// Another one for each account.
    account: u64,
    /// Whether an answer is still to come.
    is_asked: bool,
    refused: Option<(SessionKey, Refusal)>,
    /// Whether nobody was told of that yet.
    is_news: bool,
}

impl Known {
    pub fn said(&self) -> Option<&Quota> {
        self.said.as_ref().filter(|it| !it.limits.is_empty())
    }

    /// When the session can go on, if its last prompt was refused and that was said.
    pub fn goes_on(&self, key: SessionKey) -> Option<Timestamp> {
        self.refused.filter(|it| it.0 == key)?.1.0
    }

    pub fn refuse(&mut self, key: SessionKey, refusal: Refusal) {
        (self.refused, self.is_news) = (Some((key, refusal)), true);
    }

    pub fn take_refused(&mut self) -> bool {
        std::mem::take(&mut self.is_news)
    }

    /// The number that the answer is to come with, if it is not asked for already.
    pub fn ask(&mut self) -> Option<u64> {
        (!std::mem::replace(&mut self.is_asked, true)).then_some(self.account)
    }

    /// The answer. An error says nothing, and one of the account before is not of this one.
    /// Returns whether there is something else to draw.
    pub fn answered(&mut self, account: u64, said: Option<Quota>) -> bool {
        if account != self.account {
            return false;
        }
        self.is_asked = false;
        said.is_some_and(|it| self.hear(it))
    }

    pub fn hear(&mut self, said: Quota) -> bool {
        let before = self.said.replace(said);
        let limits = |it: &Option<Quota>| it.as_ref().map(|it| it.limits.clone());
        limits(&before).unwrap_or_default() != limits(&self.said).unwrap_or_default()
    }

    /// The account may be another now. A prompt was refused all the same.
    pub fn forget(&mut self) {
        *self = Self {
            account: self.account + 1,
            is_news: self.is_news,
            ..Self::default()
        };
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn of_meter(meter: Value) -> Quota {
        Quota::read(&json!({"pools": [{"poolId": "p", "label": "Plan", "meters": [meter]}]}))
    }

    #[test]
    fn a_limit_is_read_and_what_makes_no_sense_of_it_is_left_out() {
        let quota = of_meter(
            json!({"meterId": "a", "label": "5h limit", "usedPercent": 42.5,
            "window": "PT5H", "resetsAt": "2026-10-06T18:00:00Z", "status": "warning"}),
        );
        let limit = &quota.limits[0];
        assert_eq!(limit.names, ["Plan", "5h limit"]);
        assert_eq!((limit.used, limit.window), (Some(42.5), Some(300)));
        assert_eq!(limit.resets.unwrap().to_string(), "2026-10-06T18:00:00Z");
        assert!(limit.status == Some(LimitStatus::Near) && !quota.has_more);

        for wrong in [
            json!(-5),
            json!(1e300),
            json!("50"),
            json!(null),
            json!(1000.1),
        ] {
            let quota = of_meter(json!({"usedPercent": wrong, "status": "ok"}));
            assert!(quota.limits[0].used.is_none(), "{wrong}");
            assert!(of_meter(json!({"usedPercent": wrong})).limits.is_empty());
        }
        let window = |said: Value| {
            let quota = of_meter(json!({"usedPercent": 1, "window": said, "resetsAt": said}));
            assert!(quota.limits[0].resets.is_none());
            quota.limits[0].window
        };
        for (said, minutes) in [
            ("P7D", 10_080),
            ("P1W", 10_080),
            ("P1DT12H", 2160),
            ("PT90M", 90),
        ] {
            assert_eq!(window(json!(said)), Some(minutes));
        }
        let long = format!("PT{}5H", "0".repeat(1_000_000));
        for wrong in [
            "P1M", "P1M7D", "P1Y", "-PT5H", "PT0H", "PT5S", "soon", "", "P9000D", &long,
        ] {
            assert_eq!(window(json!(wrong)), None);
        }
        assert_eq!(window(json!(5)), None);
        // A balance is no share of anything.
        assert!(
            of_meter(json!({"label": "Credits", "remaining": 12}))
                .limits
                .is_empty()
        );
        for none in [
            json!(null),
            json!({"pools": 1}),
            json!({"pools": [1, {"meters": {}}]}),
        ] {
            assert!(Quota::read(&none).limits.is_empty());
        }
    }

    #[test]
    fn a_great_many_and_long_names_are_not_kept() {
        let meter = json!({"label": "x".repeat(1_000_000), "usedPercent": 1});
        assert_eq!(of_meter(meter).limits[0].names[1].len(), NAME_LENGTH);
        let pool = json!({"label": " ", "meters": [{"usedPercent": 1}]});
        let pools = |count| Quota::read(&json!({"pools": vec![pool.clone(); count]}));
        let quota = pools(10_000);
        assert!(quota.limits.len() == MOST && quota.has_more);
        assert!(quota.limits[0].names.is_empty() && !pools(MOST).has_more);
    }

    #[test]
    fn a_refusal_is_told_once_also_if_the_account_is_another_by_then() {
        let mut known = Known {
            is_news: true,
            ..Known::default()
        };
        known.forget();
        assert!(known.take_refused() && !known.take_refused());
    }

    #[test]
    fn nothing_of_it_is_printed() {
        let quota = of_meter(json!({"label": "Secret", "usedPercent": 42}));
        assert_eq!(format!("{quota:?}"), "Quota");
        let error = |code, data| {
            let message = "No".into();
            Err::<Value, _>(RequestError::Response(ResponseError {
                code,
                message,
                data,
            }))
        };
        let data = json!({"resetsAt": "2026-10-06T18:00:00Z", "poolId": "plan"});
        let mut answer = error(QUOTA_EXCEEDED, Some(data.clone()));
        let refusal = take_refusal(&mut answer).unwrap();
        assert!(refusal.0.is_some());
        let printed = format!("{refusal:?} {answer:?}");
        assert!(
            !printed.contains("2026") && !printed.contains("plan"),
            "{printed}"
        );
        assert!(
            take_refusal(&mut error(QUOTA_EXCEEDED, None))
                .unwrap()
                .0
                .is_none()
        );
        // What another error has is its own.
        let mut other = error(-32603, Some(data));
        assert!(take_refusal(&mut other).is_none());
        assert!(format!("{other:?}").contains("plan"));
        assert!(take_refusal(&mut Ok(Value::Null)).is_none());
    }
}
