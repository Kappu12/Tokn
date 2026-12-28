use chrono::{Datelike, Local, NaiveDate, TimeZone};
use serde::{Deserialize, Serialize};
use std::fs;
use tokn::{
    collector::{Roots, Snapshot},
    usage::Agent,
};

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Period {
    #[default]
    Day,
    Month,
    Total,
}
impl Period {
    pub const ALL: [Self; 3] = [Self::Day, Self::Month, Self::Total];
    pub fn label(self) -> &'static str {
        match self {
            Self::Day => "Day",
            Self::Month => "Month",
            Self::Total => "Total",
        }
    }
    pub fn contains(self, date: NaiveDate, now: NaiveDate) -> bool {
        date <= now
            && match self {
                Self::Day => date == now,
                Self::Month => now.year() == date.year() && now.month() == date.month(),
                Self::Total => true,
            }
    }
    pub fn total(self, data: &Snapshot) -> (u64, String) {
        self.total_on(data, Local::now().date_naive())
    }
    pub fn total_on(self, data: &Snapshot, now: NaiveDate) -> (u64, String) {
        let mut tokens = 0u64;
        let mut usd = 0.;
        let mut priced = false;
        for (day, models) in &data.days {
            if self.contains(*day, now) {
                tokens = models.values().copied().fold(tokens, u64::saturating_add);
                if let Some(cost) = data.costs.get(day) {
                    usd += cost.usd;
                    priced |= cost.covered > 0;
                }
            }
        }
        let price = if tokens == 0 || priced {
            format!("${usd:.2}")
        } else {
            String::new()
        };
        (tokens, price)
    }
}
#[derive(Clone, Copy, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub check_daily: bool,
    pub floating: bool,
    pub hide_icon: bool,
    pub opacity: u8,
    pub lines: [usize; 2],
    pub logo: bool,
    pub header: Period,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            check_daily: true,
            floating: false,
            hide_icon: false,
            opacity: 95,
            lines: [1, 2],
            logo: true,
            header: Period::Day,
        }
    }
}
impl Settings {
    pub const CHOICES: [&'static str; 10] = [
        "Off",
        "Quota left",
        "Tokens today",
        "Tokens this month",
        "Total tokens",
        "Cost today",
        "Cost this month",
        "Total cost",
        "Codex quota left",
        "Claude quota left",
    ];
    pub fn load() -> Self {
        let mut s: Self = fs::read(Roots::default().data.join("settings.json"))
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        s.lines = s.lines.map(|n| if n < Self::CHOICES.len() { n } else { 0 });
        s.opacity = s.opacity.clamp(72, 100);
        s
    }
    pub fn save(self) {
        let path = Roots::default().data;
        if let Ok(v) = serde_json::to_vec_pretty(&self) {
            let _ = tokn::sync::private_write(&path.join("settings.json"), &v);
        }
    }
    pub fn bar(self, data: &Snapshot) -> [String; 2] {
        self.bar_at(data, Local::now().timestamp())
    }
    pub fn tooltip(self, labels: &[String; 2]) -> String {
        let mut text = String::from("Tokn");
        for (choice, label) in self.lines.into_iter().zip(labels) {
            if !label.is_empty()
                && let Some(name) = Self::CHOICES.get(choice)
            {
                text.push_str(&format!("\n{name} · {label}"));
            }
        }
        text
    }
    fn bar_at(self, data: &Snapshot, now: i64) -> [String; 2] {
        let today = Local.timestamp_opt(now, 0).single().unwrap().date_naive();
        self.lines.map(|choice| match choice {
            2..=4 => crate::panel::count(Period::ALL[choice - 2].total_on(data, today).0),
            5..=7 => Period::ALL[choice - 5].total_on(data, today).1,
            1 | 8 | 9 => data
                .limits
                .iter()
                .filter(|(agent, _)| {
                    matches!(
                        (choice, agent),
                        (1, _) | (8, Agent::Codex) | (9, Agent::Claude)
                    )
                })
                .flat_map(|(_, ls)| ls)
                .filter(|l| {
                    l.observed <= now
                        && l.reset.is_none_or(|t| t > now)
                        && (0.0..=100.0).contains(&l.used)
                })
                // A stale agent must not pin the combined line while the other
                // one is still reporting fresh usage.
                .max_by(|a, b| {
                    b.stale(now)
                        .cmp(&a.stale(now))
                        .then(a.used.total_cmp(&b.used))
                        .then(a.observed.cmp(&b.observed))
                })
                .map(|w| {
                    let left = tokn::quota_percent(100. - w.used);
                    if !w.stale(now) {
                        left
                    } else if cfg!(target_os = "macos") {
                        format!("◷ {left}")
                    } else {
                        format!("{left} (last known)")
                    }
                })
                .unwrap_or_default(),
            _ => String::new(),
        })
    }
    pub fn icon_visible(self) -> bool {
        !self.floating || !self.hide_icon
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokn::usage::Limit;

    #[test]
    fn tray_prefers_fresh_constraints_and_keeps_agent_choices_separate() {
        let mut data = Snapshot::default();
        let limit = |used, observed| Limit {
            used,
            observed,
            reset: Some(3000),
            minutes: Some(300),
        };
        data.limits.push((Agent::Claude, vec![limit(100., 1)]));
        data.limits
            .push((Agent::Codex, vec![limit(12., 999), limit(51., 998)]));
        let settings = Settings {
            lines: [1, 9],
            ..Settings::default()
        };
        let labels = settings.bar_at(&data, 1000);
        assert_eq!(labels[0], "49%");
        assert!(labels[1].contains("0%") && labels[1] != "0%");
        data.limits[0].1[0] = limit(72., 1000);
        let settings = Settings {
            lines: [1, 8],
            ..settings
        };
        assert_eq!(settings.bar_at(&data, 1000), ["28%", "49%"]);
    }

    #[test]
    fn tray_reserves_endpoints_for_actual_limits() {
        let mut data = Snapshot::default();
        let settings = Settings {
            lines: [8, 0],
            ..Settings::default()
        };
        data.limits.push((
            Agent::Codex,
            vec![Limit {
                used: 0.1,
                observed: 1000,
                reset: None,
                minutes: Some(300),
            }],
        ));
        let labels = settings.bar_at(&data, 1000);
        assert_eq!(labels, [">99%", ""]);
        assert_eq!(settings.tooltip(&labels), "Tokn\nCodex quota left · >99%");
        assert_eq!(settings.bar_at(&data, 999)[0], "");
        data.limits[0].1[0].used = 99.9;
        assert_eq!(settings.bar_at(&data, 1000)[0], "<1%");
        data.limits[0].1[0].used = 100.;
        assert_eq!(settings.bar_at(&data, 1000)[0], "0%");
        data.limits[0].1[0].used = f64::NAN;
        assert_eq!(settings.bar_at(&data, 1000)[0], "");
    }

    #[test]
    fn tray_rolls_today_and_month_over_on_the_same_snapshot() {
        let mut data = Snapshot::default();
        let settings = Settings {
            lines: [2, 3],
            ..Settings::default()
        };
        let t = Local.with_ymd_and_hms(2026, 6, 30, 12, 0, 0).unwrap();
        data.days
            .entry(t.date_naive())
            .or_default()
            .insert("test".into(), 210);
        assert_eq!(settings.bar_at(&data, t.timestamp()), ["210", "210"]);
        assert_eq!(settings.bar_at(&data, t.timestamp() + 86400), ["0", "0"]);
    }

    #[test]
    fn tray_distinguishes_stale_expired_and_refreshed_readings() {
        let mut data = Snapshot::default();
        let settings = Settings::default();
        data.limits.push((
            Agent::Codex,
            vec![Limit {
                used: 98.,
                observed: 100,
                reset: Some(2000),
                minutes: Some(10080),
            }],
        ));
        assert_eq!(settings.bar_at(&data, 1000)[0], "2%");
        let stale = settings.bar_at(&data, 1001);
        assert!(stale[0].contains("2%") && stale[0] != "2%");
        assert_eq!(settings.bar_at(&data, 2000)[0], "");
        let w = &mut data.limits[0].1[0];
        w.observed = 2001;
        w.used = 0.;
        w.reset = Some(9000);
        assert_eq!(settings.bar_at(&data, 2001)[0], "100%");
    }
}
