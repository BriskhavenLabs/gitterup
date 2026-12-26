//! Explicit Mac-only check. Use a test namespace, a random account and an
//! ephemeral signing key. No real GitHub registration or network is involved.
use super::*;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode};
use security_framework::{os::macos::keychain::SecKeychain, passwords::delete_generic_password};
use std::{
    io::Write,
    process::{Command, Stdio},
};

// Apple Security framework results. A locked Keychain must never be
// mistaken for successful removal or duplicate prevention.
const DUPLICATE_ITEM: i32 = -25299;
const ITEM_NOT_FOUND: i32 = -25300;
fn status<T>(result: Result<T>) -> Option<i32> {
    result
        .err()?
        .downcast_ref::<security_framework::base::Error>()
        .map(|error| error.code())
}

struct Entry(u64);

impl Drop for Entry {
    fn drop(&mut self) {
        let _ = delete_generic_password(SERVICE, &self.0.to_string());
    }
}

fn generate() -> Result<Vec<u8>> {
    let out = Command::new("/usr/bin/openssl")
        .args(["genrsa", "2048"])
        .output()?;
    ensure!(out.status.success(), "Unable to generate a disposable key");
    Ok(out.stdout)
}

fn public_key(pem: &[u8]) -> Result<String> {
    let mut child = Command::new("/usr/bin/openssl")
        .args(["rsa", "-pubout"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    child
        .stdin
        .take()
        .context("Missing key input")?
        .write_all(pem)?;
    let out = child.wait_with_output()?;
    ensure!(
        out.status.success(),
        "Could not extract the test public key"
    );
    Ok(String::from_utf8(out.stdout)?)
}

#[test]
#[ignore = "Creates and removes a temporary test-only Mac Keychain item"]
fn keychain_registration_survives_a_new_process() -> Result<()> {
    let _interaction = SecKeychain::disable_user_interaction()?;
    const CHILD: &str = "GITTERUP_TRIAL_READER";
    if let Some(account) = std::env::var_os(CHILD) {
        let id = account.to_string_lossy().parse::<u64>()?;
        let app = Registration {
            id,
            slug: "example-app".into(),
            owner: Account {
                login: "example".into(),
            },
        };
        let public = std::env::var("GITTERUP_TRIAL_PUBLIC")?;
        let check = decode::<Value>(
            &app.jwt()?,
            &DecodingKey::from_rsa_pem(public.as_bytes())?,
            &Validation::new(Algorithm::RS256),
        )?;
        ensure!(
            check.claims["iss"].as_str() == account.to_str(),
            "Wrong registration"
        );
        return Ok(());
    }
    let id = rand::random::<u64>() | 1;
    ensure!(
        status(key(id)) == Some(ITEM_NOT_FOUND),
        "Cannot confirm the temporary account is unused"
    );
    ensure!(
        save_key(id, "invalid").is_err() && status(key(id)) == Some(ITEM_NOT_FOUND),
        "Invalid key was accepted"
    );
    let first = generate()?;
    let public = public_key(&first)?;
    save_key(id, std::str::from_utf8(&first)?)?;
    // Own cleanup only after a successful insert, never after a collision.
    let entry = Entry(id);
    let second = generate()?;
    let rejected = save_key(id, std::str::from_utf8(&second)?);
    ensure!(
        status(rejected) == Some(DUPLICATE_ITEM),
        "A second key replaced an existing registration"
    );
    ensure!(key(id)? == first, "Original key changed");
    let result = Command::new(std::env::current_exe()?)
        .args([
            "--ignored",
            "--exact",
            "connection::keychain_trial::keychain_registration_survives_a_new_process",
        ])
        .env(CHILD, id.to_string())
        .env("GITTERUP_TRIAL_PUBLIC", public)
        .output()?;
    ensure!(
        result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
        "New process could not verify the saved signing key"
    );
    drop(entry);
    ensure!(
        status(key(id)) == Some(ITEM_NOT_FOUND),
        "The trial item was not removed"
    );
    let app = Registration {
        id,
        slug: "example-app".into(),
        owner: Account {
            login: "example".into(),
        },
    };
    let missing = app
        .jwt()
        .err()
        .context("Unexpected signing success after removal")?;
    ensure!(
        matches!(missing.downcast_ref::<Issue>(), Some(Issue::SigningKey))
            && Issue::warning(&missing, "unknown").contains("Keychain"),
        "Missing key recovery advice was lost"
    );
    Ok(())
}
