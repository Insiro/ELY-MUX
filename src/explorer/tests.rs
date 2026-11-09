use super::*;

/// A throwaway key, never the classes Explorer reads.
fn scratch(name: &str) -> String {
    format!(r"Software\ELYTerminalTest\{}-{name}", std::process::id())
}

#[test]
fn the_menu_is_added_read_and_removed_under_its_classes() {
    let classes = scratch("menu");
    let exe = Path::new(r"C:\Program Files\ELYTerminal\elyterminal.exe");
    assert_eq!(read(&classes, exe).expect("a read"), Entry::Absent);
    add(&classes, exe, "Open in ELYTerminal").expect("added");
    assert_eq!(read(&classes, exe).expect("a read"), Entry::Ours);
    let label = text(&format!(r"{classes}\{}", ENTRIES[1])).expect("a read");
    assert_eq!(label, Some("Open in ELYTerminal".into()));
    let moved = Path::new(r"D:\Tools\elyterminal.exe");
    assert_eq!(
        read(&classes, moved).expect("a read"),
        Entry::Other(r#""C:\Program Files\ELYTerminal\elyterminal.exe" "%V""#.into())
    );
    remove(&classes).expect("removed");
    assert_eq!(read(&classes, exe).expect("a read"), Entry::Absent);
    remove(&classes).expect("removing nothing is fine");
    let scratch = wide(classes.as_ref());
    // SAFETY: `scratch` outlives the call.
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, scratch.as_ptr()) };
}

#[test]
fn the_former_entries_show_and_go() {
    let classes = scratch("former");
    let exe = Path::new(r"C:\Tools\elyterminal.exe");
    let key = format!(r"{classes}\{}\command", FORMER[0]);
    set(&key, None, &command(exe)).expect("a former entry");
    let shown = command(exe).to_string_lossy().into_owned();
    assert_eq!(read(&classes, exe).expect("a read"), Entry::Other(shown));
    add(&classes, exe, "Open in ELY Mux").expect("added");
    assert_eq!(former(&classes).expect("a read"), None);
    assert_eq!(read(&classes, exe).expect("a read"), Entry::Ours);
    remove(&classes).expect("removed");
    let scratch = wide(classes.as_ref());
    // SAFETY: `scratch` outlives the call.
    unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, scratch.as_ptr()) };
}
