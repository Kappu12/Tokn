//! Standard, short-context API-equivalent USD. No subscription fees or tool charges.
//! Rates per million tokens from https://developers.openai.com/api/docs/pricing
//! and https://platform.claude.com/docs/en/about-claude/pricing.
use serde_json::Value;

#[derive(Default, Clone, Copy, Debug, serde::Serialize, serde::Deserialize)]
pub struct Cost {
    pub usd: f64,
    pub covered: u64,
}

pub fn estimate(model: &str, usage: &Value, claude: bool, total: u64) -> Cost {
    let n = |k: &str| usage[k].as_u64().unwrap_or(0);
    let output = n("output_tokens");
    let input = n("input_tokens");
    let (fresh, hit, write, long) = if claude {
        let write = n("cache_creation_input_tokens");
        let long = usage["cache_creation"]["ephemeral_1h_input_tokens"]
            .as_u64()
            .unwrap_or(0)
            .min(write);
        (input, n("cache_read_input_tokens"), write - long, long)
    } else {
        let hit = n("cached_input_tokens").min(input);
        let write = n("cache_write_input_tokens").min(input - hit);
        (input - hit - write, hit, write, 0)
    };
    let Some((base, out, read)) = rates(model) else {
        return Cost::default();
    };
    let tokens = fresh
        .saturating_add(hit)
        .saturating_add(write)
        .saturating_add(long)
        .saturating_add(output);
    if tokens == 0 || tokens > total {
        return Cost::default();
    }
    let usd = (fresh as f64 * base
        + hit as f64 * read
        + output as f64 * out
        + write as f64 * base * 1.25
        + long as f64 * base * 2.)
        / 1e6;
    Cost {
        usd,
        covered: tokens,
    }
}

fn rates(model: &str) -> Option<(f64, f64, f64)> {
    let key = model.rsplit('/').next()?;
    let key = if key.len() > 11
        && key.as_bytes()[key.len() - 11] == b'-'
        && chrono::NaiveDate::parse_from_str(key.get(key.len() - 10..)?, "%Y-%m-%d").is_ok()
    {
        &key[..key.len() - 11]
    } else {
        key
    };
    Some(match key {
        "gpt-6.3-astra" | "gpt-6.2-astra" => (8., 40., 0.4),
        "gpt-6.2-sol" | "gpt-6.1-sol" => (2., 10., 0.1),
        "gpt-6.1-terra" => (1., 5., 0.05),
        "gpt-6-luna" => (0.1, 0.5, 0.01),
        "gpt-6-astra" => (10., 50., 1.),
        "gpt-6-sol" => (2., 10., 0.2),
        "gpt-5.6-sol" | "gpt-5.5" => (5., 30., 0.5),
        "gpt-5.6-terra" => (2., 12., 0.2),
        "gpt-5.6-luna" => (0.2, 1.2, 0.02),
        "gpt-5.4" => (2.5, 15., 0.25),
        "gpt-5.4-mini" => (0.75, 4.5, 0.075),
        "gpt-5.3-codex" | "gpt-5.2-codex" | "gpt-5.2" => (1.75, 14., 0.175),
        "gpt-5.1-codex" | "gpt-5.1-codex-max" | "gpt-5-codex" => (1.25, 10., 0.125),
        "gpt-5.1-codex-mini" => (0.25, 2., 0.025),
        s if s.starts_with("claude-opus-5-5") => (4., 20., 0.2),
        s if s.starts_with("claude-opus-4-1") || s.starts_with("claude-opus-4-2025") => {
            (15., 75., 1.5)
        }
        s if s.starts_with("claude-opus-4") || s.starts_with("claude-opus-5") => (5., 25., 0.5),
        s if s.starts_with("claude-sonnet-5-5") => (2., 10., 0.1),
        s if s.starts_with("claude-sonnet-5") => (2., 10., 0.2),
        s if s.starts_with("claude-sonnet-4") || s.starts_with("claude-3-7-sonnet") => {
            (3., 15., 0.3)
        }
        s if s.starts_with("claude-haiku-4-5") => (1., 5., 0.1),
        _ => return None,
    })
}
