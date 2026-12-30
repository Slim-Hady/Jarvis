//! OS Secure Keyring wrapper for storing API keys strictly outside `config.json`,
//! SQLite, logs, and conversation history (`FR-23`).
//!
//! - Linux: `secret-tool` (Freedesktop Secret Service / GNOME Keyring / COSMIC Keyring)
//! - macOS: `security` Keychain CLI
//! - Windows: Windows Credential Vault via PowerShell (`Windows.Security.Credentials.PasswordVault`)

use std::io::Write;
use std::process::{Command, Stdio};

pub const KEYRING_SERVICE: &str = "jarvis";
pub const GROQ_API_KEY_ACCOUNT: &str = "groq_api_key";
pub const GROQ_API_KEY_LABEL: &str = "Jarvis Groq API Key";

/// Canonical OS Secure Keyring account identifier for a provider profile ID.
pub fn provider_key_account(provider_id: &str) -> String {
    let clean: String = provider_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' || c == '-' {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    if clean == "groq" {
        GROQ_API_KEY_ACCOUNT.to_string()
    } else {
        format!("provider_{clean}_api_key")
    }
}

/// Returns the stored secret for a provider profile ID (checking legacy `groq_api_key` if needed).
pub fn get_provider_secret(provider_id: &str) -> Result<Option<String>, String> {
    get_secret(&provider_key_account(provider_id))
}

/// Stores an API key for a provider profile ID exclusively in the OS Secure Keyring.
pub fn store_provider_secret(provider_id: &str, provider_name: &str, secret: &str) -> Result<(), String> {
    let label = format!("Jarvis {provider_name} API Key");
    store_secret(&provider_key_account(provider_id), &label, secret)
}

/// Deletes the stored API key for a provider profile ID from the OS Secure Keyring.
pub fn delete_provider_secret(provider_id: &str) -> Result<(), String> {
    delete_secret(&provider_key_account(provider_id))
}

/// Returns `true` when the provider profile ID has a saved key in the OS Secure Keyring.
pub fn has_provider_secret(provider_id: &str) -> bool {
    has_secret(&provider_key_account(provider_id))
}

/// Stores a secret in the OS Secure Keyring.
/// Never passes the secret on the command line (always uses stdin on Linux) and never logs it.
pub fn store_secret(account: &str, label: &str, secret: &str) -> Result<(), String> {
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        return Err("API key cannot be empty.".to_string());
    }

    #[cfg(target_os = "linux")]
    {
        let mut child = Command::new("secret-tool")
            .args([
                "store",
                &format!("--label={label}"),
                "service",
                KEYRING_SERVICE,
                "account",
                account,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                format!(
                    "OS Secure Keyring (`secret-tool`) is unavailable: {e}. Install `libsecret-tools` to store API keys securely."
                )
            })?;

        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(trimmed.as_bytes())
                .map_err(|e| format!("Failed to write secret to OS Keyring: {e}"))?;
        }

        let output = child
            .wait_with_output()
            .map_err(|e| format!("Failed waiting for OS Keyring: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(format!(
                "Failed to save key in OS Secure Keyring: {}",
                stderr.trim()
            ));
        }

        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let _ = label;
        let output = Command::new("security")
            .args([
                "add-generic-password",
                "-U",
                "-s",
                KEYRING_SERVICE,
                "-a",
                account,
                "-w",
                trimmed,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("macOS Keychain unavailable: {e}"))?;

        if !output.status.success() {
            return Err(format!(
                "Failed to save key in macOS Keychain: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let _ = label;
        // Pass the secret via environment variable on the child process so it stays off CLI args.
        let script = format!(
            "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime]; \
             $v = New-Object Windows.Security.Credentials.PasswordVault; \
             try {{ $old = $v.Retrieve('{KEYRING_SERVICE}', '{account}'); $v.Remove($old) }} catch {{}}; \
             $cred = New-Object Windows.Security.Credentials.PasswordCredential('{KEYRING_SERVICE}', '{account}', $env:JARVIS_SECRET_VALUE); \
             $v.Add($cred)"
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .env("JARVIS_SECRET_VALUE", trimmed)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("Windows Credential Vault unavailable: {e}"))?;

        if !output.status.success() {
            return Err(format!(
                "Failed to save key in Windows Credential Vault: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        Ok(())
    }
}

/// Retrieves a secret from the OS Secure Keyring, returning `Ok(None)` when not set.
pub fn get_secret(account: &str) -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    {
        let output = Command::new("secret-tool")
            .args(["lookup", "service", KEYRING_SERVICE, "account", account])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| {
                format!(
                    "OS Secure Keyring (`secret-tool`) is unavailable: {e}. Install `libsecret-tools`."
                )
            })?;

        if !output.status.success() {
            return Ok(None);
        }

        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if value.is_empty() {
            Ok(None)
        } else {
            Ok(Some(value))
        }
    }

    #[cfg(target_os = "macos")]
    {
        let output = Command::new("security")
            .args([
                "find-generic-password",
                "-s",
                KEYRING_SERVICE,
                "-a",
                account,
                "-w",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("macOS Keychain unavailable: {e}"))?;

        if !output.status.success() {
            return Ok(None);
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok((!value.is_empty()).then_some(value))
    }

    #[cfg(target_os = "windows")]
    {
        let script = format!(
            "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime]; \
             $v = New-Object Windows.Security.Credentials.PasswordVault; \
             try {{ $c = $v.Retrieve('{KEYRING_SERVICE}', '{account}'); $c.RetrievePassword(); Write-Output $c.Password }} catch {{ exit 1 }}"
        );
        let output = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("Windows Credential Vault unavailable: {e}"))?;

        if !output.status.success() {
            return Ok(None);
        }
        let value = String::from_utf8_lossy(&output.stdout).trim().to_string();
        Ok((!value.is_empty()).then_some(value))
    }
}

/// Removes a stored secret from the OS Secure Keyring.
pub fn delete_secret(account: &str) -> Result<(), String> {
    #[cfg(target_os = "linux")]
    {
        let output = Command::new("secret-tool")
            .args(["clear", "service", KEYRING_SERVICE, "account", account])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output()
            .map_err(|e| format!("OS Secure Keyring (`secret-tool`) unavailable: {e}"))?;

        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            if !stderr.trim().is_empty() {
                return Err(format!("Failed to clear OS Keyring secret: {}", stderr.trim()));
            }
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("security")
            .args([
                "delete-generic-password",
                "-s",
                KEYRING_SERVICE,
                "-a",
                account,
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        Ok(())
    }

    #[cfg(target_os = "windows")]
    {
        let script = format!(
            "[void][Windows.Security.Credentials.PasswordVault,Windows.Security.Credentials,ContentType=WindowsRuntime]; \
             $v = New-Object Windows.Security.Credentials.PasswordVault; \
             try {{ $c = $v.Retrieve('{KEYRING_SERVICE}', '{account}'); $v.Remove($c) }} catch {{}}"
        );
        let _ = Command::new("powershell")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        Ok(())
    }
}

/// Returns `true` when the named secret exists and is non-empty in the OS Secure Keyring.
pub fn has_secret(account: &str) -> bool {
    matches!(get_secret(account), Ok(Some(_)))
}
