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

#[test]
fn a_window_left_unmaximized_writes_no_maximized_field() {
    let settings: Settings = serde_json::from_str("{}").expect("every field has a default");
    assert!(!settings.window_maximized, "a first start is not maximized");
    let text = serde_json::to_string(&settings).expect("settings write");
    assert!(
        !text.contains("window_maximized"),
        "an older build reads it"
    );
    let maximized = Settings {
        window_maximized: true,
        ..Settings::default()
    };
    let text = serde_json::to_string(&maximized).expect("settings write");
    assert!(text.contains("\"window_maximized\":true"));
    let read: Settings = serde_json::from_str(&text).expect("it reads back");
    assert!(read.window_maximized);
}

#[test]
fn switches_on_by_default_are_written_only_when_off() {
    let text = serde_json::to_string(&Settings::default()).expect("settings write");
    assert!(!text.contains("paste_protection"), "{text}");
    assert!(!text.contains("extend_padding_background"), "{text}");
    let off = Settings {
        paste_protection: false,
        extend_padding_background: false,
        ..Settings::default()
    };
    let text = serde_json::to_string(&off).expect("settings write");
    let read: Settings = serde_json::from_str(&text).expect("it reads back");
    assert!(!read.paste_protection && !read.extend_padding_background);
}
