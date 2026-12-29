use super::*;
use chrono::{DateTime, Utc};

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamPrice {
    pub currency: String,
    pub unit: u32,
    pub input: f64,
    pub output: f64,
    pub cache_read: Option<f64>,
    pub cache_creation: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Type)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamRate {
    pub room_id: String,
    pub generation: u32,
    pub key: String,
    pub version: u32,
    pub effective_at: String,
    pub price: Option<TeamPrice>,
}

impl TeamPrice {
    fn check(&self) -> AppResult<()> {
        require(
            !self.currency.trim().is_empty()
                && !self.currency.chars().any(char::is_control)
                && self.unit > 0
                && [
                    Some(self.input),
                    Some(self.output),
                    self.cache_read,
                    self.cache_creation,
                ]
                .into_iter()
                .flatten()
                .all(|x| x.is_finite() && x >= 0.0),
            "请检查币种、计价单位和非负单价",
        )
    }

    fn amount(&self, u: &TeamRequestUsage) -> Option<f64> {
        let tokens = |v: f64| v.is_finite() && v >= 0.0 && v.fract() == 0.0;
        let (input, output) = (u.input_tokens?, u.output_tokens?);
        let read = u.cache_read_tokens.unwrap_or_default();
        let write = u.cache_creation_tokens.unwrap_or_default();
        if ![input, output, read, write].into_iter().all(tokens) || input < read + write {
            return None;
        }
        let charge = |count: f64, rate: Option<f64>| {
            if count == 0.0 {
                Some(0.0)
            } else {
                rate.map(|p| count * p)
            }
        };
        let sum = (input - read - write) * self.input
            + output * self.output
            + charge(read, self.cache_read)?
            + charge(write, self.cache_creation)?;
        let cost = sum / f64::from(self.unit);
        cost.is_finite().then_some(cost)
    }
}

impl TeamState {
    pub(super) fn set_price(
        &mut self,
        room_id: String,
        generation: u32,
        key: String,
        version: u32,
        mut price: Option<TeamPrice>,
    ) -> AppResult<()> {
        require(
            self.rooms.iter().any(|r| {
                r.id == room_id
                    && r.generation == generation
                    && self
                        .turns
                        .iter()
                        .filter(|t| {
                            t.room_id == room_id
                                && t.generation == generation
                                && t.project_id == r.project_id
                        })
                        .flat_map(|t| &t.usage)
                        .any(|u| u.price_key.as_ref() == Some(&key))
            }),
            "当前群没有这个模型的可核算请求",
        )?;
        let current = self
            .rates
            .iter()
            .rev()
            .find(|r| r.room_id == room_id && r.generation == generation && r.key == key);
        require(
            current.map_or(0, |r| r.version) == version,
            "计价设置已变更，请重新载入",
        )?;
        if let Some(p) = price.as_mut() {
            p.check()?;
            p.currency = p.currency.trim().to_owned();
        }
        self.rates.push(TeamRate {
            room_id,
            generation,
            key,
            version: increment(version)?,
            effective_at: Utc::now().to_rfc3339(),
            price,
        });
        Ok(())
    }

    pub(super) fn priced_usage(
        &self,
        turn: &TeamTurn,
        mut usage: TeamRequestUsage,
    ) -> TeamRequestUsage {
        let Ok(time) = DateTime::parse_from_rfc3339(&usage.created_at) else {
            return usage;
        };
        let Some(rate) = self.rates.iter().rev().find(|r| {
            usage.price_key.as_ref() == Some(&r.key)
                && r.room_id == turn.room_id
                && turn.generation == r.generation
                && DateTime::parse_from_rfc3339(&r.effective_at).is_ok_and(|start| start <= time)
        }) else {
            return usage;
        };
        let Some(p) = rate.price.as_ref() else {
            return usage;
        };
        let optional = |x: Option<f64>| x.map(|x| x.to_string()).unwrap_or_else(|| "未设置".into());
        usage.price_version = Some(format!("v{} · {}", rate.version, rate.effective_at));
        usage.price_basis = Some(format!(
            "每 {} Token · {} · 输入 {} · 输出 {} · 缓存读 {} · 缓存写 {}",
            p.unit,
            p.currency,
            p.input,
            p.output,
            optional(p.cache_read),
            optional(p.cache_creation)
        ));
        if let Some(value) = p.amount(&usage) {
            usage.currency = Some(p.currency.clone());
            usage.cost = Some(value);
        }
        usage
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn usage(input: f64, output: f64) -> TeamRequestUsage {
        TeamRequestUsage {
            price_key: Some("m".into()),
            input_tokens: Some(input),
            output_tokens: Some(output),
            created_at: Utc::now().to_rfc3339(),
            ..Default::default()
        }
    }

    #[test]
    fn team_price_snapshot_has_no_backdating_and_separates_cached_units() {
        let mut state = TeamState::default();
        let id = "room".to_owned();
        state.rooms.push(TeamRoom {
            id: id.clone(),
            ..Default::default()
        });
        let before = usage(100.0, 20.0);
        let turn = TeamTurn {
            room_id: id.clone(),
            usage: vec![before.clone()],
            ..Default::default()
        };
        state.turns.push(turn.clone());
        let price = TeamPrice {
            input: 1.0,
            output: 2.0,
            unit: 1000,
            currency: "测试单位".into(),
            cache_read: Some(0.0),
            cache_creation: Some(2.0),
        };
        assert_eq!(state.priced_usage(&turn, before.clone()).cost, None);
        state.rooms[0].project_id = Some("another".into());
        assert!(
            state
                .set_price(id.clone(), 0, "m".into(), 0, Some(price.clone()))
                .is_err()
        );
        state.rooms[0].project_id = None;
        assert!(
            state
                .set_price(
                    id.clone(),
                    0,
                    "m".into(),
                    0,
                    Some(TeamPrice {
                        unit: 0,
                        ..price.clone()
                    })
                )
                .is_err()
        );
        assert!(
            state
                .set_price(
                    id.clone(),
                    0,
                    "m".into(),
                    0,
                    Some(TeamPrice {
                        output: -1.0,
                        ..price.clone()
                    })
                )
                .is_err()
        );
        assert!(
            state
                .set_price(id.clone(), 0, "forged".into(), 0, Some(price.clone()))
                .is_err()
        );
        assert!(
            state
                .set_price(id.clone(), 1, "m".into(), 0, Some(price.clone()))
                .is_err()
        );
        state
            .set_price(id.clone(), 0, "m".into(), 0, Some(price.clone()))
            .unwrap();
        state.rates[0].effective_at = "2021-01-01T00:00:00+00:00".into();
        let mut stale = before;
        stale.created_at = "2020-12-31T23:59:59Z".into();
        assert!(state.priced_usage(&turn, stale).cost.is_none());
        let mut rows = vec![];
        for (a, b) in [(100., 20.), (200., 30.), (300., 40.), (400., 50.)] {
            rows.push(state.priced_usage(&turn, usage(a, b)));
        }
        assert!((rows.iter().map(|u| u.cost.unwrap()).sum::<f64>() - 1.28).abs() < 1e-9);
        assert!(
            rows.iter()
                .all(|u| u.price_version.is_some() && u.price_basis.is_some())
        );
        let mut cached = usage(100., 20.);
        cached.cache_read_tokens = Some(20.);
        cached.cache_creation_tokens = Some(10.);
        assert_eq!(state.priced_usage(&turn, cached.clone()).cost, Some(0.13));
        assert_eq!(
            TeamPrice {
                cache_read: None,
                ..price.clone()
            }
            .amount(&cached),
            None
        );
        cached.cache_read_tokens = Some(91.);
        assert_eq!(price.amount(&cached), None);
        assert_eq!(price.amount(&usage(0., 0.)), Some(0.));
        let mut missing = usage(50., 10.);
        missing.price_key = None;
        assert_eq!(state.priced_usage(&turn, missing).cost, None);
        assert!(state.set_price(id.clone(), 0, "m".into(), 0, None).is_err());
        state.set_price(id, 0, "m".into(), 1, None).unwrap();
        assert_eq!(state.priced_usage(&turn, usage(50., 10.)).cost, None);
        assert_eq!(rows[0].cost, Some(0.14));
    }
}
