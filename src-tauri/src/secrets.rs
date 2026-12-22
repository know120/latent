#[cfg(not(any(target_os = "android", target_os = "ios")))]
const SERVICE_NAME: &str = "com.latent.app";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageResult {
    Keychain,
    FileFallback,
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn entry_for(provider: &str) -> Result<keyring::Entry, String> {
    keyring::Entry::new(SERVICE_NAME, &format!("api-key:{}", provider))
        .map_err(|e| e.to_string())
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn get_api_key(provider: &str) -> Option<String> {
    let entry = entry_for(provider).ok()?;
    match entry.get_password() {
        Ok(secret) if !secret.trim().is_empty() => Some(secret),
        _ => None,
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn get_api_key(_provider: &str) -> Option<String> {
    None
}

/// Persist an API key in the OS keychain (Secret Service on Linux).
/// Returns `Keychain` when stored securely, or `FileFallback` if the keychain is unavailable.
#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn set_api_key(provider: &str, api_key: &str) -> StorageResult {
    let Ok(entry) = entry_for(provider) else {
        return StorageResult::FileFallback;
    };

    let trimmed = api_key.trim();
    if trimmed.is_empty() {
        // Treat missing entry as clean deletion.
        return match entry.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => StorageResult::Keychain,
            Err(_) => StorageResult::FileFallback,
        };
    }

    match entry.set_password(trimmed) {
        Ok(()) => StorageResult::Keychain,
        Err(e) => {
            log::warn!(
                "OS keychain unavailable for provider '{}': {}. Falling back to 0600 config.json.",
                provider,
                e
            );
            StorageResult::FileFallback
        }
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn set_api_key(_provider: &str, _api_key: &str) -> StorageResult {
    StorageResult::FileFallback
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
pub fn probe_keychain_available() -> bool {
    let probe_key = "__latent_probe__";
    let Ok(entry) = keyring::Entry::new(SERVICE_NAME, probe_key) else {
        return false;
    };
    match entry.get_password() {
        Ok(_) | Err(keyring::Error::NoEntry) => true,
        Err(_) => false,
    }
}

#[cfg(any(target_os = "android", target_os = "ios"))]
pub fn probe_keychain_available() -> bool {
    false
}
