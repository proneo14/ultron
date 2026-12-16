//! Live UI Automation test against a Notepad this test starts and then kills.
//! Ignored by default: `cargo test -p ultron-ui -- --ignored`.
#![cfg(windows)]

use std::process::{Child, Command};
use std::time::Duration;

/// Kills the spawned Notepad even if the test panics.
struct Spawned(Child);

impl Drop for Spawned {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "opens a Notepad window"]
fn reads_notepad_tree() {
    let notepad = Spawned(Command::new("notepad.exe").spawn().expect("start notepad"));
    let pid = notepad.0.id();
    let reader = ultron_ui::UiReader::new().expect("ui automation");
    let snap = reader.process(pid, Duration::from_secs(10), 300).expect("snapshot");
    let tree = &snap.tree;
    println!("{}", tree.to_prompt_text());

    assert_eq!(tree.process_id, pid);
    assert!(tree.title.to_lowercase().contains("notepad"), "title {:?}", tree.title);
    let editor = tree
        .iter()
        .into_iter()
        .find(|n| n.role == "document" || n.role == "edit")
        .expect("an edit or document control");
    assert!(snap.element(&editor.id).is_some(), "id maps back to a live element");
    assert!(tree.iter().iter().any(|n| n.role == "menuitem" || n.role == "menubar"), "has a menu");
}
