use crate::models::PortRuleMatchType;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PresetService {
    pub id: String,
    pub name: String,
    pub category: String,
    pub description: String,
    pub domains: Vec<String>,
    pub match_type: PortRuleMatchType,
    pub icon_key: String,
    pub color: String,
}

static PRESET_SERVICES: LazyLock<Vec<PresetService>> = LazyLock::new(|| {
    let raw = include_str!("../../../shared/preset-services.json");
    serde_json::from_str(raw).unwrap_or_else(|err| {
        tracing::error!("Failed to parse embedded shared/preset-services.json: {err}");
        Vec::new()
    })
});

#[must_use]
pub fn all_preset_services() -> &'static [PresetService] {
    &PRESET_SERVICES
}

#[must_use]
pub fn find_preset_service(id: &str) -> Option<&'static PresetService> {
    let needle = id.trim();
    all_preset_services()
        .iter()
        .find(|preset| preset.id.eq_ignore_ascii_case(needle))
}

pub fn filter_preset_services(category: Option<&str>, query: Option<&str>) -> Vec<&'static PresetService> {
    let cat = category
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("all"))
        .map(str::to_ascii_lowercase);
    let q = query.map(str::trim).filter(|s| !s.is_empty()).map(str::to_lowercase);
    all_preset_services()
        .iter()
        .filter(|preset| {
            let cat_ok = cat.as_deref().is_none_or(|c| preset.category.eq_ignore_ascii_case(c));
            let query_ok = q.as_deref().is_none_or(|needle| {
                preset.id.to_lowercase().contains(needle)
                    || preset.name.to_lowercase().contains(needle)
                    || preset.description.to_lowercase().contains(needle)
                    || preset.domains.iter().any(|d| d.to_lowercase().contains(needle))
            });
            cat_ok && query_ok
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_all_35_shared_preset_services() {
        let presets = all_preset_services();
        assert_eq!(presets.len(), 35);
        assert!(find_preset_service("openai").is_some());
        assert!(find_preset_service("claude").is_some());
        assert!(find_preset_service("github").is_some());
        assert!(!filter_preset_services(Some("ai"), None).is_empty());
        assert!(!filter_preset_services(None, Some("anthropic")).is_empty());
    }
}
