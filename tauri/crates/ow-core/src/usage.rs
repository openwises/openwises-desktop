//! The usage bar: per AI family the 5-hour and weekly use (percent) with reset
//! times, plus the subscription's end date. Data comes from the centre's
//! subscription list; the node's `~/.openwises/usage.json` in the workspace (when
//! the node writes one) adds reset times and fresher numbers.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::api::Subscription;

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct FamilyUsage {
    pub family: String,
    pub name: String,
    /// 0..=100, None = not reported.
    pub h5_pct: Option<f64>,
    pub week_pct: Option<f64>,
    /// Unix seconds, None = unknown.
    pub h5_reset: Option<i64>,
    pub week_reset: Option<i64>,
    /// Empty = fine; "reauth" = the AI account at the node needs a new sign-in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub state: String,
    /// 80% of the 5-hour allowance used: from the centre's warning, or the numbers.
    pub h5_warn: bool,
}

#[derive(Debug, Clone, Default, Serialize, PartialEq)]
pub struct UsageBar {
    pub subscription_id: String,
    pub node_name: String,
    pub plan_name: String,
    pub families: Vec<FamilyUsage>,
    /// Unix seconds; 0 = none.
    pub expires: i64,
    pub renewal_label: String,
    /// When the numbers were reported (Unix seconds); 0 = unknown.
    pub updated: i64,
}

/// `usage.json` as a node may write it. Both shapes are accepted:
/// `{"updated":..,"families":{"claude":{"h5_pct":..,"h5_reset":..,"week_pct":..,"week_reset":..}}}`
/// or `{"updated":..,"families":[{"family":"claude",...}]}`.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
struct NodeFamily {
    family: String,
    name: String,
    h5_pct: Option<f64>,
    week_pct: Option<f64>,
    h5_reset: Option<i64>,
    week_reset: Option<i64>,
    /// Node 1.0.14+: ok | upstream_signed_out | no_data.
    state: String,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum Families {
    Map(BTreeMap<String, NodeFamily>),
    List(Vec<NodeFamily>),
}

#[derive(Debug, Deserialize)]
struct NodeUsage {
    #[serde(default)]
    updated: i64,
    families: Families,
}

fn centre_warns(a: &crate::api::AiFamily) -> bool { a.usage.as_ref().and_then(|u| u.h5_warn).unwrap_or(false) }

fn clamp(p: Option<f64>) -> Option<f64> {
    p.filter(|v| v.is_finite()).map(|v| v.clamp(0.0, 100.0))
}

fn reset(r: Option<i64>) -> Option<i64> {
    r.filter(|v| *v > 0)
}

pub fn from_subscription(sub: &Subscription) -> UsageBar {
    UsageBar {
        subscription_id: sub.id.clone(),
        node_name: if sub.node.name.is_empty() { sub.node.host.clone() } else { sub.node.name.clone() },
        plan_name: sub.plan.name.clone(),
        families: sub
            .ai
            .iter()
            .map(|a| FamilyUsage {
                family: a.family.clone(),
                name: if a.name.is_empty() { a.family.clone() } else { a.name.clone() },
                h5_pct: clamp(a.usage.as_ref().and_then(|u| u.h5_pct)),
                week_pct: clamp(a.usage.as_ref().and_then(|u| u.week_pct)),
                h5_reset: reset(a.usage.as_ref().and_then(|u| u.h5_reset.or(u.h5_reset_at))),
                week_reset: reset(a.usage.as_ref().and_then(|u| u.week_reset)),
                state: if a.usage_state == "upstream_signed_out" { "reauth".into() } else { String::new() },
                h5_warn: centre_warns(a) || clamp(a.usage.as_ref().and_then(|u| u.h5_pct)).is_some_and(|p| p >= 80.0),
            })
            .collect(),
        expires: sub.period_end.max(0),
        renewal_label: sub.renewal.label.clone(),
        updated: sub.usage_updated.max(0),
    }
}

/// Merges the node's usage file (when newer) into the bar. Invalid input is ignored.
pub fn merge_node_usage(bar: &mut UsageBar, text: &str) {
    let Ok(n) = serde_json::from_str::<NodeUsage>(text.trim()) else { return };
    if n.updated > 0 && bar.updated > 0 && n.updated < bar.updated {
        // Still take reset times, which the centre does not have.
        merge(bar, n, false);
        return;
    }
    merge(bar, n, true);
}

fn merge(bar: &mut UsageBar, n: NodeUsage, take_numbers: bool) {
    let updated = n.updated;
    let list: Vec<NodeFamily> = match n.families {
        Families::Map(m) => m.into_iter().map(|(k, mut v)| {
            if v.family.is_empty() {
                v.family = k;
            }
            v
        })
        .collect(),
        Families::List(l) => l,
    };
    for f in list {
        let key = f.family.to_ascii_lowercase();
        if key.is_empty() || key.len() > 32 {
            continue;
        }
        let slot = match bar.families.iter_mut().position(|x| x.family.eq_ignore_ascii_case(&key)) {
            Some(i) => &mut bar.families[i],
            None => {
                if bar.families.len() >= 8 {
                    continue;
                }
                bar.families.push(FamilyUsage { family: key.clone(), name: if f.name.is_empty() { key.clone() } else { f.name.chars().take(32).collect() }, ..Default::default() });
                bar.families.last_mut().expect("just pushed")
            }
        };
        if take_numbers {
            slot.state = if f.state == "upstream_signed_out" { "reauth".into() } else { String::new() };
            if let Some(v) = clamp(f.h5_pct) {
                slot.h5_pct = Some(v);
            }
            if let Some(v) = clamp(f.week_pct) {
                slot.week_pct = Some(v);
            }
        }
        if let Some(r) = reset(f.h5_reset) {
            slot.h5_reset = Some(r);
        }
        if let Some(r) = reset(f.week_reset) {
            slot.week_reset = Some(r);
        }
    }
    if take_numbers && updated > bar.updated {
        bar.updated = updated;
    }
    for f in &mut bar.families {
        if f.h5_pct.is_some_and(|p| p >= 80.0) { f.h5_warn = true; }
    }
}

#[cfg(test)]
mod warn_tests {
    use super::*;
    #[test]
    fn h5_warning_from_the_centre_flag_or_the_numbers() {
        let sub: Subscription = serde_json::from_str(r#"{"id":"s","ai":[{"family":"claude","usage":{"h5_pct":40,"h5_warn":true,"h5_reset_at":1795290000}},{"family":"codex","usage":{"h5_pct":85}},{"family":"x","usage":{"h5_pct":10,"h5_warn":false}}]}"#).unwrap();
        let b = from_subscription(&sub);
        assert_eq!(b.families.iter().map(|f| f.h5_warn).collect::<Vec<_>>(), vec![true, true, false]);
        assert_eq!(b.families[0].h5_reset, Some(1795290000));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sub() -> Subscription {
        serde_json::from_str(
            r#"{"id":"sco_1","node":{"name":"东京","host":"api.node.example"},"plan":{"name":"Claude Max"},"period_end":1794355200,
            "renewal":{"label":"下次续费 2026-12-11"},"usage_updated":1794350000,
            "ai":[{"family":"claude","name":"Claude","usage":{"h5_pct":40,"week_pct":120}},{"family":"codex","name":"Codex","usage":null}]}"#,
        )
        .unwrap()
    }

    #[test]
    fn bar_from_the_centre() {
        let b = from_subscription(&sub());
        assert_eq!(b.node_name, "东京");
        assert_eq!(b.families[0].h5_pct, Some(40.0));
        assert_eq!(b.families[0].week_pct, Some(100.0), "clamped");
        assert_eq!(b.families[1].h5_pct, None);
        assert_eq!(b.expires, 1794355200);
    }

    #[test]
    fn node_file_adds_resets_and_newer_numbers() {
        let mut b = from_subscription(&sub());
        merge_node_usage(&mut b, r#"{"updated":1794350600,"families":{"claude":{"h5_pct":55,"h5_reset":1794360000,"week_reset":1794800000},"codex":{"h5_pct":5}}}"#);
        assert_eq!(b.families[0].h5_pct, Some(55.0));
        assert_eq!(b.families[0].h5_reset, Some(1794360000));
        assert_eq!(b.families[1].h5_pct, Some(5.0));
        assert_eq!(b.updated, 1794350600);

        let mut b = from_subscription(&sub());
        merge_node_usage(&mut b, r#"{"updated":1000,"families":[{"family":"claude","h5_pct":1,"week_reset":1794800000}]}"#);
        assert_eq!(b.families[0].h5_pct, Some(40.0), "older numbers are not taken");
        assert_eq!(b.families[0].week_reset, Some(1794800000));

        let before = from_subscription(&sub());
        let mut b = before.clone();
        merge_node_usage(&mut b, "not json");
        merge_node_usage(&mut b, "");
        assert_eq!(b, before);
    }
}

#[cfg(test)]
mod usage_state_tests {
    use super::*;
    use crate::api::{Me, Subscription};
    #[test]
    fn upstream_signed_out_becomes_reauth_and_unknown_is_ignored() {
        let sub: Subscription = serde_json::from_str(r#"{"id":"s","ai":[{"family":"claude","name":"Claude","usage_state":"upstream_signed_out"},{"family":"codex","name":"Codex","usage_state":"something_new"}]}"#).unwrap();
        let bar = from_subscription(&sub);
        assert_eq!(bar.families[0].state, "reauth");
        assert_eq!(bar.families[1].state, "");
    }
    #[test]
    fn node_family_state_without_numbers_names_the_family() {
        let sub: Subscription = serde_json::from_str(r#"{"id":"s"}"#).unwrap();
        let mut bar = from_subscription(&sub);
        merge_node_usage(&mut bar, r#"{"updated":1,"families":{"claude":{"name":"Claude","state":"upstream_signed_out"}}}"#);
        assert_eq!(bar.families.len(), 1);
        assert_eq!((bar.families[0].name.as_str(), bar.families[0].state.as_str(), bar.families[0].h5_pct), ("Claude", "reauth", None));
    }
    #[test]
    fn features_default_off_and_parse_when_sent() {
        let me: Me = serde_json::from_str(r#"{"id":"u","links":{}}"#).unwrap();
        assert!(!me.features.sharer_zero_cost && !me.features.node_host);
        let me: Me = serde_json::from_str(r#"{"id":"u","features":{"sharer_zero_cost":true,"node_host":true}}"#).unwrap();
        assert!(me.features.sharer_zero_cost && me.features.node_host);
    }
}
