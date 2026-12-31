//! Signs rwasr with a self-signed certificate that stays the same across builds.
//!
//! macOS ties a permission to the program's designated requirement. For the ad-hoc signature that
//! the linker makes, that is the hash of one particular build. With a certificate it is the bundle
//! identifier plus the certificate, which every later build signed the same way also satisfies.
use anyhow::{Context, Result, bail};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

pub const IDENTITY: &str = "rwasr Local Code Signing";
pub const IDENTIFIER: &str = "io.rwasr.rwasr";
const CODESIGN: &str = "/usr/bin/codesign";
const VALID_DAYS: &str = "3650";
/// Only guards the bundle for the moment between creating and importing it, in a private directory.
const PASSPHRASE: &str = "rwasr";

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Signature {
    Unsigned,
    AdHoc,
    Signed {
        authority: Option<String>,
        /// The designated requirement.
        designated: String,
    },
}

impl Signature {
    /// `details` is what `codesign -dv --verbose=4` prints, `requirement` what `-d -r -` prints.
    fn parse(details: &str, requirement: &str) -> Result<Self> {
        let field = |name: &str| details.lines().find_map(|line| line.strip_prefix(name));
        if field("Signature=") == Some("adhoc") {
            return Ok(Self::AdHoc);
        }
        let designated = requirement
            .lines()
            .find_map(|line| line.trim_start_matches("# ").strip_prefix("designated => "))
            .context("codesign reported no designated requirement")?;
        Ok(Self::Signed {
            authority: field("Authority=").map(Into::into),
            designated: designated.to_owned(),
        })
    }

    /// Whether macOS will recognize the next build signed this way as the same program.
    pub fn survives_rebuilds(&self) -> bool {
        matches!(self, Self::Signed { designated, .. } if !designated.contains("cdhash "))
    }

    pub fn is_by(&self, identity: &Identity) -> bool {
        let leaf = format!("certificate leaf = H\"{}\"", identity.sha1.to_lowercase());
        let name = format!("identifier \"{IDENTIFIER}\"");
        matches!(self, Self::Signed { designated, .. }
            if designated.contains(&leaf) && designated.contains(&name))
    }
}

impl std::fmt::Display for Signature {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unsigned => f.write_str("not signed"),
            Self::AdHoc => f.write_str("ad-hoc signed"),
            Self::Signed { authority, .. } => match authority {
                Some(authority) => write!(f, "signed by \"{authority}\""),
                None => f.write_str("signed by an unnamed certificate"),
            },
        }
    }
}

pub fn inspect(bin: &Path) -> Result<Signature> {
    let details = output(Command::new(CODESIGN).args(["-dv", "--verbose=4"]).arg(bin))?;
    let text = String::from_utf8_lossy(&details.stderr);
    if !details.status.success() {
        if text.contains("code object is not signed at all") {
            return Ok(Signature::Unsigned);
        }
        bail!("cannot read the signature: {}", text.trim());
    }
    let requirement = checked(Command::new(CODESIGN).args(["-d", "-r", "-"]).arg(bin))?;
    Signature::parse(&text, &requirement)
}

/// A certificate with its private key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Identity {
    pub sha1: String,
    pub name: String,
}

/// Where identities are kept.
#[derive(Default)]
pub struct Keychain {
    /// `None` is the user's own: the search list for lookups, the default keychain for new items.
    path: Option<PathBuf>,
}

impl Keychain {
    #[cfg(test)]
    fn at(path: PathBuf) -> Self {
        Self { path: Some(path) }
    }

    /// Finds a usable identity by its exact name. It need not be trusted: codesign signs with it
    /// all the same, and macOS compares the certificate itself, not its trust.
    pub fn find(&self, name: &str) -> Result<Option<Identity>> {
        let listed = checked(
            Command::new("/usr/bin/security")
                .args(["find-identity", "-p", "codesigning"])
                .args(&self.path),
        )?;
        Ok(parse_identities(&listed).find(|identity| identity.name == name))
    }

    /// Returns the identity and whether it had to be created.
    pub fn find_or_create(&self, name: &str) -> Result<(Identity, bool)> {
        if let Some(identity) = self.find(name)? {
            return Ok((identity, false));
        }
        self.create(name)?;
        let identity = self
            .find(name)?
            .context("the new certificate was imported, but macOS does not list it")?;
        Ok((identity, true))
    }

    fn create(&self, name: &str) -> Result<()> {
        check_name(name)?;
        // Readable only by the user, and deleted with the private key in it.
        let dir = tempfile::Builder::new().prefix("rwasr-cert").tempdir()?;
        std::fs::write(
            dir.path().join("openssl.cnf"),
            format!(
                "[req]\ndistinguished_name = dn\nx509_extensions = ext\nprompt = no\n\
                 [dn]\nCN = {name}\n\
                 [ext]\nbasicConstraints = critical,CA:false\n\
                 keyUsage = critical,digitalSignature\n\
                 extendedKeyUsage = critical,codeSigning\n"
            ),
        )?;
        let here = |program| {
            let mut command = Command::new(program);
            command.current_dir(dir.path());
            command
        };
        checked(
            here("/usr/bin/openssl")
                .args(["req", "-x509", "-newkey", "rsa:2048", "-sha256", "-nodes"])
                .args(["-days", VALID_DAYS, "-config", "openssl.cnf"])
                .args(["-keyout", "key.pem", "-out", "cert.pem"]),
        )
        .context("creating the certificate")?;
        checked(
            here("/usr/bin/openssl")
                .args(["pkcs12", "-export", "-inkey", "key.pem", "-in", "cert.pem"])
                .args(["-name", name, "-passout", &format!("pass:{PASSPHRASE}")])
                .args(["-out", "identity.p12"]),
        )
        .context("bundling the certificate")?;

        // `-x` keeps the key from being exported again; `-T` lets codesign use it without asking.
        let mut import = here("/usr/bin/security");
        import
            .args(["import", "identity.p12", "-f", "pkcs12", "-P", PASSPHRASE])
            .args(["-x", "-T", CODESIGN]);
        if let Some(path) = &self.path {
            import.arg("-k").arg(path);
        }
        checked(&mut import).context("importing the certificate into the keychain")?;
        Ok(())
    }

    /// Signs `bin` in place and proves that the result does what it is for.
    pub fn sign(&self, bin: &Path, identity: &Identity) -> Result<Signature> {
        // codesign replaces the file, which would turn a symlink into a copy.
        let bin = &bin
            .canonicalize()
            .with_context(|| format!("finding {}", bin.display()))?;
        let mut sign = Command::new(CODESIGN);
        sign.args(["--force", "--timestamp=none", "--identifier", IDENTIFIER])
            .args(["--sign", &identity.sha1]);
        if let Some(path) = &self.path {
            sign.arg("--keychain").arg(path);
        }
        checked(sign.arg(bin)).with_context(|| format!("signing {}", bin.display()))?;
        checked(
            Command::new(CODESIGN)
                .args(["--verify", "--strict"])
                .arg(bin),
        )
        .context("verifying the new signature")?;
        let signature = inspect(bin)?;
        if !signature.is_by(identity) {
            bail!("the new signature is not tied to the certificate: {signature:?}");
        }
        Ok(signature)
    }
}

/// Lines look like `  1) <SHA-1> "<name>" (CSSMERR_TP_NOT_TRUSTED)`; valid ones are listed twice.
fn parse_identities(listed: &str) -> impl Iterator<Item = Identity> {
    listed.lines().filter_map(|line| {
        let (_, rest) = line.trim().split_once(") ")?;
        let (sha1, rest) = rest.split_once(" \"")?;
        let (name, problem) = rest.rsplit_once('"')?;
        let usable = matches!(problem.trim(), "" | "(CSSMERR_TP_NOT_TRUSTED)");
        let is_hash = sha1.len() == 40 && sha1.bytes().all(|b| b.is_ascii_hexdigit());
        (usable && is_hash).then(|| Identity {
            sha1: sha1.to_owned(),
            name: name.to_owned(),
        })
    })
}

/// The name goes into an OpenSSL config file, where other characters have a meaning.
fn check_name(name: &str) -> Result<()> {
    let plain = |c: char| c.is_ascii_alphanumeric() || " .,_-()@:".contains(c);
    if name.is_empty() || name.len() > 64 || name.trim() != name || !name.chars().all(plain) {
        bail!(
            "cannot create a certificate named {name:?}: use up to 64 ASCII letters, digits, spaces and .,_-()@:"
        );
    }
    Ok(())
}

/// Returns stdout, or stderr as the error.
fn checked(command: &mut Command) -> Result<String> {
    let out = output(command)?;
    if !out.status.success() {
        let message = String::from_utf8_lossy(&out.stderr);
        bail!(
            "{} failed ({}): {}",
            command.get_program().display(),
            out.status,
            message.trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout).into_owned())
}

fn output(command: &mut Command) -> Result<Output> {
    command
        .output()
        .with_context(|| format!("running {}", command.get_program().display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keychain of its own that is deleted afterwards. `security` keeps its search list under
    /// `HOME`, so with another `HOME` it cannot change the user's.
    struct Throwaway {
        dir: tempfile::TempDir,
        path: PathBuf,
    }

    impl Throwaway {
        fn new() -> Self {
            let dir = tempfile::tempdir_in("/tmp").unwrap();
            std::fs::create_dir_all(dir.path().join("Library/Preferences")).unwrap();
            let path = dir.path().join("test.keychain-db");
            let keychain = Self { dir, path };
            keychain.security(&["create-keychain", "-p", "test"]);
            keychain.security(&["unlock-keychain", "-p", "test"]);
            keychain
        }

        fn security(&self, args: &[&str]) {
            let out = Command::new("/usr/bin/security")
                .env("HOME", self.dir.path())
                .args(args)
                .arg(&self.path)
                .output()
                .unwrap();
            assert!(out.status.success(), "{args:?}: {out:?}");
        }
    }

    impl Drop for Throwaway {
        fn drop(&mut self) {
            let _ = Command::new("/usr/bin/security")
                .env("HOME", self.dir.path())
                .arg("delete-keychain")
                .arg(&self.path)
                .status();
        }
    }

    #[test]
    fn different_builds_get_the_same_requirement() {
        let throwaway = Throwaway::new();
        let keychain = Keychain::at(throwaway.path.clone());
        assert_eq!(keychain.find(IDENTITY).unwrap(), None);
        let (identity, created) = keychain.find_or_create(IDENTITY).unwrap();
        assert!(created);
        let again = keychain.find_or_create(IDENTITY).unwrap();
        assert_eq!(again, (identity.clone(), false));
        assert_eq!(keychain.find("rwasr").unwrap(), None);

        // Two different programs stand in for two builds.
        let signed = ["/bin/echo", "/bin/cat"].map(|program| {
            let bin = throwaway.dir.path().join("rwasr");
            std::fs::copy(program, &bin).unwrap();
            assert!(!inspect(&bin).unwrap().is_by(&identity));
            let link = throwaway.dir.path().join("link");
            let _ = std::fs::remove_file(&link);
            std::os::unix::fs::symlink(&bin, &link).unwrap();
            let signature = keychain.sign(&link, &identity).unwrap();
            assert!(link.is_symlink());
            assert_eq!(inspect(&bin).unwrap(), signature);
            signature
        });
        assert!(signed[0].survives_rebuilds());
        assert_eq!(signed[0], signed[1]);
        let Signature::Signed {
            authority,
            designated,
        } = &signed[0]
        else {
            panic!("{signed:?}");
        };
        assert_eq!(authority.as_deref(), Some(IDENTITY));
        assert!(designated.starts_with("identifier \"io.rwasr.rwasr\" and certificate leaf"));
    }

    #[test]
    fn unsigned_and_ad_hoc_programs_are_told_apart() {
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("tool");
        std::fs::copy("/bin/echo", &bin).unwrap();
        checked(Command::new(CODESIGN).arg("--remove-signature").arg(&bin)).unwrap();
        assert_eq!(inspect(&bin).unwrap(), Signature::Unsigned);
        checked(Command::new(CODESIGN).args(["--sign", "-"]).arg(&bin)).unwrap();
        let ad_hoc = inspect(&bin).unwrap();
        assert_eq!(ad_hoc, Signature::AdHoc);
        assert!(!ad_hoc.survives_rebuilds());
        assert!(inspect(&dir.path().join("missing")).is_err());
    }

    #[test]
    fn signature_details_are_parsed() {
        let details = "Identifier=com.example\nSignature size=9000\nAuthority=Developer ID Application: A (B)\nAuthority=Apple Root CA\n";
        let requirement = "Executable=/x\ndesignated => anchor apple generic\n";
        let parsed = Signature::parse(details, requirement).unwrap();
        let expected = Signature::Signed {
            authority: Some("Developer ID Application: A (B)".into()),
            designated: "anchor apple generic".into(),
        };
        assert_eq!(parsed, expected);
        assert!(Signature::parse(details, "").is_err());
        let by_hash = Signature::parse(details, "# designated => cdhash H\"00\"").unwrap();
        assert!(!by_hash.survives_rebuilds());
    }

    #[test]
    fn expired_identities_are_not_used() {
        let hash = "92F850169069B528A0DB57D38984205CDDD451A8";
        let listed = format!(
            "Policy: Code Signing\n  Matching identities\n  1) {hash} \"old\" (CSSMERR_TP_CERT_EXPIRED)\n  2) {hash} \"mine (x)\" (CSSMERR_TP_NOT_TRUSTED)\n     2 identities found\n\n  Valid identities only\n  1) {hash} \"trusted\"\n     1 valid identities found\n"
        );
        let names: Vec<_> = parse_identities(&listed).map(|i| i.name).collect();
        assert_eq!(names, ["mine (x)", "trusted"]);
    }

    #[test]
    fn names_that_openssl_would_misread_are_refused() {
        for good in [IDENTITY, "Me (dev) 2.0"] {
            assert!(check_name(good).is_ok(), "{good}");
        }
        for bad in ["", " x", "a\n[ext]", "a$HOME", "a#b", "名前"] {
            assert!(check_name(bad).is_err(), "{bad:?}");
        }
    }
}
