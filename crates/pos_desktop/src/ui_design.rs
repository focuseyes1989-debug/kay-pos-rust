//! Opt-in presentation only. Existing clients stay Classic until explicitly saved.
use std::collections::HashMap;
pub const KEY: &str = "ui_design";
pub const CSS: &str = include_str!("../assets/flat-ui.css");
pub fn value(value: Option<&str>) -> &'static str {
    if value == Some("flat") { "flat" } else { "classic" }
}
pub fn selection(settings: &HashMap<String,String>) -> &'static str {
    value(settings.get(KEY).map(String::as_str))
}
pub fn valid(value: &str) -> bool { matches!(value, "" | "classic" | "flat") }
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interface_style_defaults_and_validation() {
        assert_eq!(selection(&HashMap::new()),"classic");
        for raw in ["", "classic", "unknown", "FLAT"] { assert_eq!(value(Some(raw)),"classic"); }
        assert_eq!(value(Some("flat")),"flat");
        assert!(valid("flat") && valid("classic") && valid("")); assert!(!valid("unknown"));
    }
    #[test]
    fn flat_rules_are_screen_only_and_opt_in() {
        assert!(CSS.contains("@media screen"));
        // Every qualified rule is rooted at the opt-in shell. Classic and print stay unchanged.
        for block in CSS.split('}') {
            if let Some((selector,_))=block.rsplit_once('{') {
                assert!(selector.contains("[data-ui-design=\"flat\"]"),"unscoped rule: {selector}");
            }
        }
        assert!(!CSS.contains("@font-face") && !CSS.contains("z-index:") && !CSS.contains("display:none"));
    }
}
