//! Defaults of settings taken from upstream, and a saved value kept.

use super::*;

#[test]
fn edge_grounds_extend_unless_turned_off() {
    let settings: Settings = serde_json::from_str("{}").expect("every field has a default");
    assert!(
        settings.extend_padding_background,
        "edge grounds extend by default"
    );
    let off: Settings =
        serde_json::from_str(r#"{"extend_padding_background": false}"#).expect("parses");
    assert!(!off.extend_padding_background);
}

#[test]
fn natural_text_editing_is_on_by_default_on_macos_and_a_saved_false_stays() {
    let settings: Settings = serde_json::from_str("{}").expect("every field has a default");
    assert_eq!(settings.natural_text_editing, cfg!(target_os = "macos"));
    let settings: Settings =
        serde_json::from_str(r#"{"natural_text_editing": false}"#).expect("a saved switch reads");
    assert!(!settings.natural_text_editing);
}
