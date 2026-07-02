use rusqlite::OptionalExtension;
use serde::Serialize;
use tauri::State;

use crate::{
    audit::{self, AuditResult},
    error::{CmdError, CmdResult},
    AppState,
};

// ── Ping ──────────────────────────────────────────────────────────────────────

#[derive(Serialize)]
pub struct PingResult {
    pub alive: bool,
    pub latency_ms: Option<u32>,
    pub host: String,
}

#[tauri::command]
pub async fn cmd_ping_host(
    state: State<'_, AppState>,
    host: String,
) -> CmdResult<PingResult> {
    {
        let user = state.current_user.lock().unwrap();
        if user.is_none() {
            return Err(CmdError { code: "UNAUTHENTICATED", message: "Not logged in".into() });
        }
    }

    let output = tokio::process::Command::new("ping")
        .args(["-n", "1", "-w", "2000", &host])
        .output()
        .await
        .map_err(|e| CmdError { code: "INTERNAL_ERROR", message: format!("ping exec: {e}") })?;

    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let alive = output.status.success() && (stdout.contains("TTL=") || stdout.contains("ttl="));

    let latency_ms = if alive {
        stdout
            .lines()
            .find(|l| l.contains("Average"))
            .and_then(|l| l.split("= ").last())
            .and_then(|s| s.trim_end_matches("ms").trim().parse::<u32>().ok())
    } else {
        None
    };

    Ok(PingResult { alive, latency_ms, host })
}

// ── Network share / UNC path browser ─────────────────────────────────────────

#[derive(Serialize, Clone)]
pub struct NetFsEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: Option<u64>,
    pub modified: Option<i64>,
    pub readonly: bool,
}

#[tauri::command]
pub async fn cmd_net_list_dir(
    state: State<'_, AppState>,
    path: String,
) -> CmdResult<Vec<NetFsEntry>> {
    {
        let user = state.current_user.lock().unwrap();
        if user.is_none() {
            return Err(CmdError { code: "UNAUTHENTICATED", message: "Not logged in".into() });
        }
    }

    let dir_iter = std::fs::read_dir(&path).map_err(|e| CmdError {
        code: "NET_FS_ERROR",
        message: format!("Cannot read '{}': {}", path, e),
    })?;

    let mut entries: Vec<NetFsEntry> = dir_iter
        .flatten()
        .map(|entry| {
            let meta = entry.metadata().ok();
            let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
            let size = meta
                .as_ref()
                .and_then(|m| if m.is_file() { Some(m.len()) } else { None });
            let modified = meta
                .as_ref()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64);
            let readonly = meta
                .as_ref()
                .map(|m| m.permissions().readonly())
                .unwrap_or(false);
            NetFsEntry {
                name: entry.file_name().to_string_lossy().into_owned(),
                is_dir,
                size,
                modified,
                readonly,
            }
        })
        .collect();

    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok(entries)
}

// ── OS credential verification + WARDEN password reset ───────────────────────

/// Outcome of probing a local Windows account with a candidate password.
pub enum OsAuth {
    /// A non-empty password was supplied and it logged on successfully.
    VerifiedWithPassword,
    /// The account genuinely has no password set.
    NoPassword,
    /// The account has a password and the supplied one did not match
    /// (this also covers "left blank but a password exists").
    WrongPassword,
    /// Some other failure (account not found, disabled, restricted, …).
    Failed(u32),
}

#[cfg(target_os = "windows")]
mod os_auth {
    use windows::core::{PCWSTR, PWSTR};
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        LogonUserW, LOGON32_LOGON_INTERACTIVE, LOGON32_PROVIDER_DEFAULT,
    };

    use super::OsAuth;

    // Win32 error codes (winerror.h).
    const ERROR_LOGON_FAILURE: u32 = 1326; // password wrong
    const ERROR_ACCOUNT_RESTRICTION: u32 = 1327; // e.g. blank password blocked by policy

    fn to_w(s: &str) -> Vec<u16> {
        s.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// Attempt an interactive logon. Returns Ok(()) on success, or the low-word
    /// Win32 error code on failure.
    fn try_logon(username: &str, password: &str) -> Result<(), u32> {
        let user_w = to_w(username);
        let pass_w = to_w(password);
        let domain_w = to_w(".");
        let mut token = HANDLE::default();
        let res = unsafe {
            LogonUserW(
                PCWSTR(user_w.as_ptr()),
                PCWSTR(domain_w.as_ptr()),
                PCWSTR(pass_w.as_ptr()),
                LOGON32_LOGON_INTERACTIVE,
                LOGON32_PROVIDER_DEFAULT,
                &mut token,
            )
        };
        match res {
            Ok(()) => {
                unsafe {
                    let _ = CloseHandle(token);
                }
                Ok(())
            }
            Err(e) => Err((e.code().0 as u32) & 0xFFFF),
        }
    }

    /// Probe an account. A blank `password` is used to detect the no-password case:
    /// with the default "limit blank password use" policy, a blank-password account
    /// fails logon with ERROR_ACCOUNT_RESTRICTION, whereas a password-protected
    /// account fails with ERROR_LOGON_FAILURE — letting us tell them apart without
    /// ever accepting a blank password when a real one exists.
    pub fn check(username: &str, password: &str) -> OsAuth {
        match try_logon(username, password) {
            Ok(()) => {
                if password.is_empty() {
                    OsAuth::NoPassword
                } else {
                    OsAuth::VerifiedWithPassword
                }
            }
            Err(code) => {
                if password.is_empty() {
                    match code {
                        ERROR_ACCOUNT_RESTRICTION => OsAuth::NoPassword,
                        ERROR_LOGON_FAILURE => OsAuth::WrongPassword,
                        other => OsAuth::Failed(other),
                    }
                } else if code == ERROR_LOGON_FAILURE {
                    OsAuth::WrongPassword
                } else {
                    OsAuth::Failed(code)
                }
            }
        }
    }

    /// The account name of the user the current process is running as.
    pub fn current_user() -> Option<String> {
        use windows::Win32::System::WindowsProgramming::GetUserNameW;
        // UNLEN (256) + null terminator is the documented maximum.
        let mut buf = vec![0u16; 257];
        let mut size: u32 = buf.len() as u32;
        let ok = unsafe { GetUserNameW(Some(PWSTR(buf.as_mut_ptr())), &mut size) };
        if ok.is_err() {
            return None;
        }
        let len = (size as usize).saturating_sub(1).min(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

#[cfg(not(target_os = "windows"))]
mod os_auth {
    use super::OsAuth;
    pub fn check(_username: &str, _password: &str) -> OsAuth {
        OsAuth::Failed(0)
    }
    pub fn current_user() -> Option<String> {
        None
    }
}

#[tauri::command]
pub async fn cmd_verify_os_and_reset_password(
    state: State<'_, AppState>,
    os_username: String,
    os_password: String,
    warden_username: String,
    new_password: String,
) -> CmdResult<()> {
    if new_password.len() < 6 {
        return Err(CmdError {
            code: "VALIDATION_ERROR",
            message: "New password must be at least 6 characters".into(),
        });
    }

    let os_user = os_username.clone();
    let os_pass = os_password.clone();
    let (outcome, current) = tokio::task::spawn_blocking(move || {
        (os_auth::check(&os_user, &os_pass), os_auth::current_user())
    })
    .await
    .map_err(|_| CmdError {
        code: "INTERNAL_ERROR",
        message: "Windows verification task failed".into(),
    })?;

    match outcome {
        // A password was supplied and it checked out — normal path.
        OsAuth::VerifiedWithPassword => {}

        // The account genuinely has no password. Allow the reset, but only for the
        // account the user is currently signed in to Windows as — otherwise any
        // unrelated passwordless local account could be used to hijack the reset.
        OsAuth::NoPassword => {
            let named = os_username.rsplit('\\').next().unwrap_or(&os_username);
            let is_current_user = current
                .as_deref()
                .map(|c| c.eq_ignore_ascii_case(named))
                .unwrap_or(false);
            if !is_current_user {
                return Err(CmdError {
                    code: "OS_USER_MISMATCH",
                    message: "This Windows account has no password, so identity can only be \
                              confirmed for the account you are currently signed in to Windows \
                              as. Sign in as that account, or ask another WARDEN admin to reset \
                              your password."
                        .into(),
                });
            }
        }

        // A password exists but the supplied one was wrong (or left blank) — never
        // bypass verification when the account actually has a password.
        OsAuth::WrongPassword => {
            return Err(CmdError {
                code: "AUTH_FAILED",
                message: if os_password.is_empty() {
                    "This Windows account has a password. Please enter it to continue.".into()
                } else {
                    "Windows credential verification failed. Check your OS username and password."
                        .into()
                },
            });
        }

        OsAuth::Failed(code) => {
            return Err(CmdError {
                code: "AUTH_FAILED",
                message: format!(
                    "Windows verification failed (error {code}). Check the OS username and that \
                     the account is enabled."
                ),
            });
        }
    }

    let new_hash = crate::iam::hash_password(&new_password)
        .map_err(|e| CmdError { code: "INTERNAL_ERROR", message: e.to_string() })?;

    let db = state.db.lock().unwrap();

    // Locate the target admin and any stored MFA secret. A user recovering a
    // forgotten password may also have lost their authenticator device, so the
    // reset clears MFA to avoid a second lockout.
    let existing: Option<(String, Option<String>)> = db
        .query_row(
            "SELECT id, mfa_secret_ref FROM app_users WHERE username = ?1 AND role = 'Admin'",
            rusqlite::params![warden_username],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?)),
        )
        .optional()
        .map_err(|e| CmdError { code: "DB_ERROR", message: e.to_string() })?;

    let (user_id, mfa_ref) = existing.ok_or_else(|| CmdError {
        code: "NOT_FOUND",
        message: format!("Admin user '{}' not found", warden_username),
    })?;

    // Reset the password and disable MFA in a single update.
    db.execute(
        "UPDATE app_users \
         SET password_hash = ?1, mfa_secret_ref = NULL, mfa_enabled = 0, updated_at = datetime('now') \
         WHERE id = ?2",
        rusqlite::params![new_hash, user_id],
    )
    .map_err(|e| CmdError { code: "DB_ERROR", message: e.to_string() })?;

    // Drop the orphaned TOTP secret from the OS credential vault, if any.
    if let Some(vault_ref) = mfa_ref {
        crate::vault::delete(&vault_ref).ok();
    }

    audit::log(
        &db,
        &warden_username,
        "AUTH_PASSWORD_RESET",
        Some(&user_id),
        AuditResult::Ok,
        Some("Password reset via Windows verification; MFA disabled"),
    )
    .ok();

    Ok(())
}
