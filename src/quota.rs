use crate::canvas::Canvas;
use chrono::{Local, TimeZone};
use tokn::usage::{Agent, Limit};

const FG: u32 = 0xfff3f6fa;
const DIM: u32 = 0xffb4becd;
const BLUE: u32 = 0xff90c8ff;
const LINE: u32 = 0xff444b57;
fn stamp(t: i64, format: &str) -> String {
    Local
        .timestamp_opt(t, 0)
        .single()
        .map(|d| d.format(format).to_string())
        .unwrap_or_default()
}

pub fn popup(
    c: &mut Canvas,
    top: f32,
    agent: Agent,
    w: &Limit,
    history: &[Limit],
    text: [String; 3],
) {
    let now = Local::now();
    let today = now.date_naive();
    let mut daily = [0f64; 14];
    let mut known = [false; 14];
    let mut last: Option<&Limit> = None;
    let mut points = Vec::new();
    let (begin, end) = match (w.reset, w.minutes) {
        (Some(t), Some(m)) if m > 0 => (t.saturating_sub(i64::from(m) * 60), t),
        _ => (now.timestamp() - 86400, now.timestamp()),
    };
    for p in history.iter().filter(|s| s.minutes == w.minutes) {
        if p.observed >= begin && p.observed <= end && p.same_window(w) {
            let x = (p.observed - begin) as f32 / (end - begin) as f32;
            points.push((x, p.used as f32 / 100.));
        }
        if let Some(prev) = last
            && let Some(date) = Local.timestamp_opt(p.observed, 0).single()
        {
            let age = (today - date.date_naive()).num_days();
            if (0..14).contains(&age) && p.observed >= prev.observed {
                let ix = 13 - age as usize;
                if prev.same_window(p) {
                    daily[ix] += (p.used - prev.used).max(0.);
                    known[ix] = true;
                } else if prev.reset.is_some_and(|t| t <= p.observed) && p.reset > prev.reset {
                    daily[ix] += p.used;
                    known[ix] = true;
                }
            }
        }
        last = Some(p);
    }
    c.box_fill(13., top + 4., 364., 342., 14., 0x55000000);
    c.box_fill(13., top, 364., 342., 14., 0xff485161);
    c.box_fill(14., top + 1., 362., 340., 13., 0xff232831);
    c.label(
        &format!("{} · {}", agent.name(), w.label()),
        28.,
        top + 21.,
        182.,
        15,
        true,
        false,
        FG,
    );
    let prefix = if w.stale(now.timestamp()) {
        "Last · "
    } else {
        ""
    };
    c.end(
        &format!("{prefix}{} left", tokn::quota_percent(100. - w.used)),
        361.,
        top + 21.,
        140.,
        14,
        FG,
    );
    c.text(&text[0], 28., top + 46., 187., 13, BLUE);
    c.end(&text[1], 361., top + 46., 141., 11, DIM);
    c.text("Remaining over time", 28., top + 72., 166., 12, FG);
    c.end(
        &stamp(w.observed, "%b %-d, %H:%M"),
        361.,
        top + 72.,
        156.,
        11,
        DIM,
    );
    let y = top + 89.;
    for i in 0..=2 {
        let v = y + 25. * i as f32;
        c.line(65., v, 360., v, 1., LINE);
    }
    c.text("100%", 28., y, 37., 10, DIM);
    c.text("0%", 28., y + 50., 37., 10, DIM);
    if w.minutes.is_some() && w.reset.is_some() {
        for i in 0..27 {
            let u = i as f32 / 27.;
            c.line(
                65. + 294. * u,
                y + 50. * u,
                70. + 294. * u,
                y + 50. * u + 0.85,
                1.,
                0xff5d7a99,
            );
        }
    }
    let mut previous = None;
    for (x, v) in points {
        let (px, py) = (65. + 294. * x, y + 50. * v);
        if let Some((a, b)) = previous {
            c.line(a, b, px, b, 1.8, BLUE);
            c.line(px, b, px, py, 1.8, BLUE);
        }
        previous = Some((px, py));
    }
    if let Some((x, y)) = previous {
        c.box_fill(x - 2.5, y - 2.5, 5., 5., 2.5, BLUE)
    } else {
        c.text("No observations yet", 134., y + 24., 190., 12, DIM)
    }
    c.text(&stamp(begin, "%b %-d"), 65., y + 64., 100., 11, DIM);
    c.end(&stamp(end, "%b %-d"), 361., y + 64., 100., 11, DIM);
    c.line(28., top + 170., 361., top + 170., 1., LINE);
    c.text("Daily quota usage", 28., top + 188., 165., 12, FG);
    c.end("Last 14 days", 361., top + 188., 138., 11, DIM);
    let max = daily.iter().copied().fold(1., f64::max);
    for (j, &v) in daily.iter().enumerate() {
        let x = 32. + j as f32 * 23.6;
        let h = 46. * (v / max) as f32;
        if known[j] {
            c.box_fill(
                x,
                top + 249. - h,
                15.,
                h.max(1.),
                3.,
                if j == 13 { BLUE } else { 0xff618eb9 },
            )
        }
    }
    c.line(28., top + 250., 361., top + 250., 1., LINE);
    c.text(
        &(today - chrono::Days::new(13)).format("%b %-d").to_string(),
        28.,
        top + 263.,
        80.,
        11,
        DIM,
    );
    c.end(
        &if known[13] {
            format!("Today · {:.1}%", daily[13])
        } else {
            "Today · no change data".into()
        },
        361.,
        top + 263.,
        194.,
        11,
        DIM,
    );
    c.text(&text[2], 28., top + 291., 333., 12, FG);
    let reset = w
        .reset
        .map(|t| format!("Resets {}", stamp(t, "%b %-d, %H:%M")))
        .unwrap_or_else(|| "Reset time unavailable".into());
    c.text(&reset, 28., top + 316., 200., 12, DIM);
    c.end("Observed changes", 361., top + 316., 136., 11, DIM);
}
