//! Commands that used to live in Daihon and moved to Sakka or Kantoku.
//!
//! Daihon keeps only the script format and progress tracking. The old command names stay
//! accepted (with any arguments) so that scripts, git hooks and agent hooks written for older
//! versions keep working: they print where the command went and what to type instead.
//! Invocations that look like they came from a hook exit with 0 so that commits and agent
//! sessions never fail because of them; invocations typed by a person exit with 2.

use std::process::ExitCode;

/// Exit code for a moved command typed by a person.
pub const MOVED_EXIT_CODE: u8 = 2;

/// The guidance (1–2 lines) and whether the invocation looks like it came from a hook.
pub fn guidance(command: &str, args: &[String]) -> Option<(String, bool)> {
    let text = match command {
        "register" => {
            let request = first_free_text(args).unwrap_or("…");
            format!(
                "`daihon register` は Sakka に移りました（Daihon は台本の形式と進み具合の管理だけになりました）。\n代わりに: sakka add \"{request}\"（対話で書くなら sakka write）"
            )
        }
        "togaki" => {
            "`daihon togaki` は Sakka に移りました（ト書きは v2 では要件・シナリオとして Sakka が書きます）。\n代わりに: sakka add \"…\"（対話で書くなら sakka write）".to_string()
        }
        "watch" => {
            "`daihon watch` は Kantoku に移りました（見張りとデーモンは Kantoku に一本化しました）。\n代わりに: kantoku watch --root .（定期的に見張るなら kantoku watch --root . --interval 15m、常駐させるなら kantoku daemon start）".to_string()
        }
        "fix" => {
            "`daihon fix` は Kantoku に移りました（修正ループは Kantoku が受け持ちます）。\n代わりに: kantoku fix（進み具合の確認は daihon status）".to_string()
        }
        "notify" => {
            "`daihon notify` は Kantoku に移りました（知らせは Kantoku が受け持ちます）。\n代わりに: kantoku notify --root .（人の確認リストを知らせるなら kantoku manual --root . --notify）".to_string()
        }
        "hook" => {
            "`daihon hook` は Kantoku に移りました（コミットのたびの見張りは Kantoku の見張りとデーモンが受け持ちます）。\n代わりに: kantoku watch --root . --interval 15m（git の post-commit に残っている `daihon watch` の行は消して構いません）".to_string()
        }
        _ => return None,
    };
    Some((text, looks_like_hook(command, args)))
}

/// Prints the guidance for a moved command and returns the exit code.
pub fn run(command: &str, args: &[String]) -> ExitCode {
    match guidance(command, args) {
        Some((text, from_hook)) => {
            eprintln!("{text}");
            if from_hook || internal_run() {
                ExitCode::SUCCESS
            } else {
                ExitCode::from(MOVED_EXIT_CODE)
            }
        }
        None => ExitCode::SUCCESS,
    }
}

/// Forms that only hooks used: the git post-commit hook ran `daihon watch --background
/// --if-changed`, and the background watcher re-ran itself with `--if-changed`.
fn looks_like_hook(command: &str, args: &[String]) -> bool {
    command == "watch"
        && args
            .iter()
            .any(|a| matches!(a.as_str(), "--background" | "--if-changed"))
}

/// Old Daihon marked processes it spawned itself with `DAIHON_INTERNAL_RUN=1`.
fn internal_run() -> bool {
    std::env::var("DAIHON_INTERNAL_RUN").is_ok_and(|v| v == "1")
}

fn first_free_text(args: &[String]) -> Option<&str> {
    let mut skip_next = false;
    for a in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if a.starts_with("--") {
            // Old flags that take a value.
            skip_next = !a.contains('=')
                && matches!(
                    a.as_str(),
                    "--parent" | "--attach-step" | "--dir" | "--agent" | "--priority"
                );
            continue;
        }
        return Some(a.as_str());
    }
    None
}
