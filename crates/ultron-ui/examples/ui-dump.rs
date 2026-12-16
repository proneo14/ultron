//! Print a window's pruned UI Automation tree.
//!
//! ```text
//! cargo run -p ultron-ui --example ui-dump                # foreground window, after 3 s
//! cargo run -p ultron-ui --example ui-dump -- --pid 1234  # a process's window
//! cargo run -p ultron-ui --example ui-dump -- --json --max 100
//! ```
//! Read-only: it never clicks or types.

#[cfg(windows)]
fn main() {
    use std::time::{Duration, Instant};

    let args: Vec<String> = std::env::args().skip(1).collect();
    let value = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();
    let json = args.iter().any(|a| a == "--json");
    let max: usize = value("--max").and_then(|v| v.parse().ok()).unwrap_or(300);
    let pid: Option<u32> = value("--pid").and_then(|v| v.parse().ok());
    let delay: u64 = value("--delay").and_then(|v| v.parse().ok()).unwrap_or(3);

    let reader = match ultron_ui::UiReader::new() {
        Ok(r) => r,
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    };
    let started = Instant::now();
    let result = match pid {
        Some(pid) => reader.process(pid, Duration::from_secs(5), max),
        None => {
            eprintln!("switch to the window to dump; reading in {delay} s...");
            std::thread::sleep(Duration::from_secs(delay));
            reader.foreground(max)
        }
    };
    match result {
        Ok(snap) => {
            let t = &snap.tree;
            if json {
                println!("{}", t.to_json());
            } else {
                println!("# {:?} pid={} nodes={} truncated={}", t.title, t.process_id, t.node_count, t.truncated);
                print!("{}", t.to_prompt_text());
            }
            eprintln!("read in {} ms", started.elapsed().as_millis());
        }
        Err(e) => {
            eprintln!("error: {e}");
            std::process::exit(1);
        }
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("ui-dump only runs on Windows");
}
