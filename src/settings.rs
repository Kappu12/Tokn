use chrono::{Datelike, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use std::fs;
use tokn::collector::{Roots, Snapshot};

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
        let now = Local::now().date_naive();
        let mut tokens = 0;
        let mut usd = 0.;
        let mut priced = false;
        for (day, models) in &data.days {
            if self.contains(*day, now) {
                tokens += models.values().sum::<u64>();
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
        s.lines = s.lines.map(|n| n.min(9));
        s.opacity = s.opacity.clamp(72, 100);
        s
    }
    pub fn save(self) {
        let path = Roots::default().data;
        if fs::create_dir_all(&path).is_ok()
            && let Ok(v) = serde_json::to_vec_pretty(&self)
        {
            let _ = fs::write(path.join("settings.json"), v);
        }
    }
    pub fn bar(self, data: &Snapshot) -> [String; 2] {
        self.bar_at(data, Local::now().timestamp())
    }
    fn bar_at(self, data: &Snapshot, now: i64) -> [String; 2] {
        self.lines.map(|choice| match choice {
            2..=4 => crate::panel::count(Period::ALL[choice - 2].total(data).0),
            5..=7 => Period::ALL[choice - 5].total(data).1,
            1 | 8 | 9 => data
                .limits
                .iter()
                .filter(|(agent, _)| {
                    choice == 1 || agent.name() == if choice == 8 { "Codex" } else { "Claude" }
                })
                .flat_map(|(_, ls)| ls)
                .filter(|l| l.reset.is_none_or(|t| t > now))
                .max_by(|a, b| a.used.total_cmp(&b.used).then(a.observed.cmp(&b.observed)))
                .map(|w| {
                    let left = 100. - w.used;
                    if !w.stale(now) {
                        format!("{left:.0}%")
                    } else if cfg!(target_os = "macos") {
                        format!("◷ {left:.0}%")
                    } else {
                        format!("{left:.0}% (last known)")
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
    use tokn::usage::{Agent, Limit};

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
