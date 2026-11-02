use serde::Serialize;
#[derive(Debug, Serialize, PartialEq, Eq)]
pub struct Compatibility {
    pub verdict: &'static str,
    pub reasons: Vec<String>,
}
/// Estimate working memory as 1.5 times model bytes plus 128 KiB per context token.
/// This deliberately reserves headroom; actual requirements depend on runtime and model.
pub fn estimate_bytes(model: u64, context: u32) -> u64 {
    model
        .saturating_add(model / 2)
        .saturating_add(u64::from(context).saturating_mul(128 * 1024))
}
pub fn compatibility(
    model_bytes: Option<u64>,
    available_bytes: Option<u64>,
    context: u32,
) -> Compatibility {
    let (Some(model), Some(available)) = (model_bytes, available_bytes) else {
        return Compatibility {
            verdict: "unknown",
            reasons: vec!["Model size or available memory is unknown".into()],
        };
    };
    let estimate = estimate_bytes(model, context);
    let verdict = if available >= estimate.saturating_mul(5) / 4 {
        "fits"
    } else if available >= estimate {
        "tight"
    } else {
        "unlikely"
    };
    Compatibility {
        verdict,
        reasons: vec![format!(
            "Estimated {estimate} bytes including context and headroom; {available} bytes available"
        )],
    }
}
pub fn catalog() -> Result<serde_json::Value, serde_json::Error> {
    serde_json::from_str(include_str!("../catalog.json"))
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn context_increases_estimate() {
        let a = compatibility(Some(1_000_000_000), Some(2_500_000_000), 1024);
        let b = compatibility(Some(1_000_000_000), Some(2_500_000_000), 8192);
        assert_eq!(a.verdict, "fits");
        assert_eq!(b.verdict, "unlikely");
        assert_eq!(catalog().unwrap().as_array().unwrap().len(), 5);
    }
}
