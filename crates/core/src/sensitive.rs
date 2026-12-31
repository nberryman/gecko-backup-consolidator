//! Heuristics for spotting files and folders that probably deserve encryption.
//!
//! These are suggestions only: the user always decides per item.

/// Why something looks sensitive. Shown to the user next to the suggestion.
pub fn sensitive_dir_reason(dir_name: &str) -> Option<&'static str> {
    match dir_name.to_ascii_lowercase().as_str() {
        ".ssh" => Some("SSH keys"),
        ".gnupg" | ".gpg" => Some("GPG keys"),
        ".aws" | ".azure" | ".gcloud" | ".kube" | ".oci" | ".doctl" => Some("Cloud credentials"),
        ".password-store" | "keychains" | ".keychain" => Some("Password store"),
        ".electrum" | ".bitcoin" | ".ethereum" | "exodus" | ".monero" | "wallets" => {
            Some("Crypto wallet")
        }
        ".docker" => Some("Container registry credentials"),
        "mobilesync" => Some("Phone backups"),
        _ => None,
    }
}

/// Returns a reason if a file name looks sensitive.
pub fn sensitive_file_reason(file_name: &str) -> Option<&'static str> {
    let n = file_name.to_ascii_lowercase();
    let ext = crate::util::ext_lower(&n);

    // Private keys and certificates.
    if matches!(
        n.as_str(),
        "id_rsa" | "id_dsa" | "id_ecdsa" | "id_ed25519" | "id_ecdsa_sk" | "id_ed25519_sk"
    ) || matches!(
        ext.as_str(),
        "pem"
            | "key"
            | "p12"
            | "pfx"
            | "ppk"
            | "jks"
            | "keystore"
            | "p8"
            | "der"
            | "asc"
            | "gpg"
            | "pgp"
            | "sec"
            | "mobileprovision"
            | "cer"
            | "crt"
    ) {
        return Some("Private key or certificate");
    }
    // Password managers and keychains.
    if matches!(
        ext.as_str(),
        "kdbx"
            | "kdb"
            | "1pif"
            | "1pux"
            | "agilekeychain"
            | "opvault"
            | "keychain"
            | "keychain-db"
            | "psafe3"
            | "bwexport"
    ) {
        return Some("Password database");
    }
    // Crypto wallets.
    if n == "wallet.dat" || n.ends_with(".wallet") || ext == "seco" {
        return Some("Crypto wallet");
    }
    // Credentials and configuration with secrets.
    if n == ".env"
        || n.starts_with(".env.")
        || matches!(
            n.as_str(),
            "credentials"
                | "credentials.json"
                | "credentials.csv"
                | ".netrc"
                | "_netrc"
                | ".pgpass"
                | ".git-credentials"
                | ".npmrc"
                | ".pypirc"
                | "secrets.json"
                | "secrets.yaml"
                | "secrets.yml"
                | "service-account.json"
                | "known_hosts"
                | "authorized_keys"
                | "htpasswd"
                | ".htpasswd"
                | "shadow"
                | "sam"
        )
        || ext == "ovpn"
        || ext == "rdp"
    {
        return Some("Credentials or secrets");
    }
    // Exported passwords.
    if (ext == "csv" || ext == "json" || ext == "txt")
        && (n.contains("password") || n.contains("passwd") || n.contains("logins"))
    {
        return Some("Password export");
    }
    // Personal/financial/identity documents (name keywords).
    const KEYWORDS: &[(&str, &str)] = &[
        ("passport", "Identity document"),
        ("driver license", "Identity document"),
        ("drivers license", "Identity document"),
        ("driver's license", "Identity document"),
        ("social security", "Identity document"),
        ("ssn", "Identity document"),
        ("birth certificate", "Identity document"),
        ("tax return", "Tax document"),
        ("taxes", "Tax document"),
        ("w-2", "Tax document"),
        ("w2 ", "Tax document"),
        ("1099", "Tax document"),
        ("1040", "Tax document"),
        ("bank statement", "Financial document"),
        ("statement_", "Financial document"),
        ("payslip", "Financial document"),
        ("paystub", "Financial document"),
        ("pay stub", "Financial document"),
        ("medical", "Medical record"),
        ("prescription", "Medical record"),
        ("insurance", "Insurance document"),
        ("recovery codes", "Recovery codes"),
        ("recovery-codes", "Recovery codes"),
        ("backup codes", "Recovery codes"),
        ("seed phrase", "Crypto wallet"),
        ("private key", "Private key or certificate"),
    ];
    let spaced = n.replace(['_', '-', '.'], " ");
    for (kw, why) in KEYWORDS {
        let kw_spaced = kw.replace(['_', '-'], " ");
        if spaced.contains(kw_spaced.trim()) {
            // Avoid matching "ssn" inside unrelated words.
            if *kw == "ssn" && !spaced.split_whitespace().any(|w| w == "ssn") {
                continue;
            }
            return Some(why);
        }
    }
    // Email archives contain years of private correspondence.
    if matches!(ext.as_str(), "pst" | "ost" | "mbox" | "olm" | "nsf") {
        return Some("Email archive");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detects() {
        assert!(sensitive_file_reason("id_ed25519").is_some());
        assert!(sensitive_file_reason("server.PEM").is_some());
        assert!(sensitive_file_reason("Passwords.kdbx").is_some());
        assert!(sensitive_file_reason(".env.production").is_some());
        assert!(sensitive_file_reason("2019 Tax Return.pdf").is_some());
        assert!(sensitive_file_reason("my_passport_scan.jpg").is_some());
        assert!(sensitive_file_reason("chrome passwords.csv").is_some());
        assert!(sensitive_dir_reason(".ssh").is_some());
    }

    #[test]
    fn ignores_ordinary() {
        assert!(sensitive_file_reason("IMG_0001.jpg").is_none());
        assert!(sensitive_file_reason("lessons.txt").is_none());
        assert!(sensitive_file_reason("classnotes.docx").is_none());
    }
}
