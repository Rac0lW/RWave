use super::confirm;
use crate::cli::SignArgs;
use crate::codesign::{self, IDENTITY, Keychain, Signature};
use anyhow::{Context, Result};
use std::io::IsTerminal;
use std::path::Path;

pub fn run(args: SignArgs) -> Result<()> {
    let bin = match args.bin {
        Some(bin) => bin,
        None => std::env::current_exe().context("finding this executable")?,
    };
    if args.status {
        return status(&bin, &args.identity);
    }
    let keychain = Keychain::default();
    if !args.create_cert
        && std::io::stdin().is_terminal()
        && keychain.find(&args.identity)?.is_none()
        && !confirm(&creation_question(&args.identity), true)?
    {
        return Ok(());
    }
    sign(&bin, &args.identity)
}

fn creation_question(identity: &str) -> String {
    format!("Create the certificate \"{identity}\" in your login keychain?")
}

fn status(bin: &Path, identity: &str) -> Result<()> {
    let signature = codesign::inspect(bin)?;
    println!("binary:       {}", bin.display());
    println!("signature:    {signature}");
    if let Signature::Signed { designated, .. } = &signature {
        println!("requirement:  {designated}");
    }
    let found = match Keychain::default().find(identity)? {
        Some(found) => format!("\"{}\" ({})", found.name, found.sha1),
        None => format!("\"{identity}\" does not exist yet"),
    };
    println!("certificate:  {found}");
    println!(
        "permissions:  {}",
        if signature.survives_rebuilds() {
            "survive a rebuild that is signed the same way"
        } else {
            "are lost with every rebuild; run `rwave sign`"
        }
    );
    Ok(())
}

/// Signs `bin`, creating the certificate if needed. A binary that is already signed stays untouched.
pub fn sign(bin: &Path, identity: &str) -> Result<()> {
    let keychain = Keychain::default();
    let (identity, created) = keychain.find_or_create(identity)?;
    if created {
        eprintln!("created the certificate \"{}\"", identity.name);
    }
    if codesign::inspect(bin)?.is_by(&identity) {
        eprintln!("already signed by \"{}\"", identity.name);
        return Ok(());
    }
    let signature = keychain.sign(bin, &identity)?;
    eprintln!("{} is now {signature}", bin.display());
    Ok(())
}

/// The signing step of `service install`. Only a certificate that the user agreed to is used, and
/// without `--sign` a failure does not stop the installation.
pub fn before_install(bin: &Path, required: bool) -> Result<()> {
    if required {
        return sign(bin, IDENTITY);
    }
    let attempt = || {
        if codesign::inspect(bin)?.survives_rebuilds() {
            return Ok(());
        }
        let agreed = Keychain::default().find(IDENTITY)?.is_some()
            || std::io::stdin().is_terminal()
                && confirm(
                    &format!(
                        "Sign rwave so that its permissions survive rebuilds? {}",
                        creation_question(IDENTITY)
                    ),
                    true,
                )?;
        if agreed {
            return sign(bin, IDENTITY);
        }
        eprintln!(
            "not signed: macOS will forget the permissions with every rebuild (`rwave sign`)"
        );
        Ok(())
    };
    attempt().or_else(|e: anyhow::Error| {
        tracing::warn!("not signed: {e:#}");
        Ok(())
    })
}
