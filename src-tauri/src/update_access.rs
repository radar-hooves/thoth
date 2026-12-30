//! What the updater sends so GitHub serves it a private repository's releases.
//!
//! Nothing is built into the app: it borrows the GitHub CLI's login on this
//! computer, if there is one, and holds it only in memory. A computer without
//! one cannot see updates while the repository is private.

use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

/// Longest a launch waits for the GitHub CLI (a locked keychain can hold it).
const LOGIN_WAIT: Duration = Duration::from_secs(2);

/// The updater plugin with the headers every update request carries.
///
/// The one `Accept` serves both requests: the feed is a raw file, which ignores
/// it, and a release asset is only sent as a file when asked for one.
pub(crate) fn updater_plugin() -> tauri_plugin_updater::Builder {
    let plugin = tauri_plugin_updater::Builder::new();
    headers(github_login())
        .into_iter()
        .fold(plugin, |plugin, (name, value)| {
            // A header GitHub could not be sent is left off: the check then fails
            // the way it does with no login.
            match plugin.header(name, value) {
                Ok(plugin) => plugin,
                Err(e) => {
                    tracing::warn!("Updater header {name} refused: {e}");
                    tauri_plugin_updater::Builder::new()
                }
            }
        })
}

fn headers(login: Option<String>) -> Vec<(&'static str, String)> {
    let mut headers = vec![("Accept", "application/octet-stream".to_string())];
    if let Some(login) = login {
        headers.push(("Authorization", format!("Bearer {login}")));
    }
    headers
}

/// Where the GitHub CLI may be. An app opened from the Dock or a launcher does
/// not inherit the shell's `PATH`.
fn gh_candidates() -> Vec<PathBuf> {
    let mut found = vec![PathBuf::from("gh")];
    if cfg!(unix) {
        found.extend(
            [
                "/opt/homebrew/bin/gh",
                "/usr/local/bin/gh",
                "/run/current-system/sw/bin/gh",
            ]
            .map(PathBuf::from),
        );
        if let Ok(user) = std::env::var("USER") {
            found.push(PathBuf::from(format!(
                "/etc/profiles/per-user/{user}/bin/gh"
            )));
        }
        if let Some(home) = dirs::home_dir() {
            found.push(home.join(".nix-profile/bin/gh"));
        }
    }
    found
}

fn github_login() -> Option<String> {
    let (send, receive) = mpsc::channel();
    std::thread::spawn(move || {
        let _ = send.send(gh_candidates().into_iter().find_map(|gh| token_from(&gh)));
    });
    receive.recv_timeout(LOGIN_WAIT).ok().flatten()
}

fn token_from(gh: &std::path::Path) -> Option<String> {
    let mut command = Command::new(gh);
    command
        .args(["auth", "token", "--hostname", "github.com"])
        .stdin(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    let output = command.output().ok().filter(|o| o.status.success())?;
    let token = String::from_utf8(output.stdout).ok()?.trim().to_string();
    (!token.is_empty()).then_some(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_login_adds_authorisation_and_without_one_nothing_is_sent() {
        assert_eq!(headers(None).len(), 1);
        let with = headers(Some("t0ken".to_string()));
        assert_eq!(with[1], ("Authorization", "Bearer t0ken".to_string()));
    }

    #[cfg(unix)]
    #[test]
    fn the_token_is_what_the_cli_prints_and_a_failure_is_no_login() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let cli = |body: &str| {
            let path = dir.path().join("gh");
            std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            token_from(&path)
        };
        assert_eq!(cli("echo abc123"), Some("abc123".to_string()));
        assert_eq!(cli("echo not logged in; exit 1"), None);
    }
}
