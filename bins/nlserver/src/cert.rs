//! The bridge's certificate.
//!
//! Web pages may only talk to `https` and `wss` servers, so the browser must
//! trust a certificate for the bridge's address. As with the stock bridge
//! (`create_cert.dll`), each computer makes its own: a certificate authority
//! that the user adds to the trusted ones ([`crate::trust`]), and a server
//! certificate signed by it.
//!
//! The authority is as harmless as one can be: it is limited to the bridge's
//! loopback address, and its private key is thrown away as soon as it has
//! signed that one certificate, so nobody can ever sign another.

use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DnType, ExtendedKeyUsagePurpose,
    GeneralSubtree, IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints,
};
use time::{Duration, OffsetDateTime};
use tokio_rustls::rustls;
use tokio_rustls::rustls::pki_types::pem::PemObject;
use tokio_rustls::rustls::pki_types::{CertificateDer, PrivateKeyDer};

type Error = Box<dyn std::error::Error + Send + Sync>;

/// The cryptography used. `ring` needs no CMake or NASM to build; that it has
/// no post-quantum key exchange does not matter on a loopback address.
#[expect(deprecated, reason = "see above")]
pub fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}

/// The stock ones last two years; after that the user has to agree again.
const VALID: Duration = Duration::days(5 * 365);

pub(crate) const CA: &str = "ca.crt";
const SERVER: &str = "server.crt";
const KEY: &str = "server.key";

/// `%LOCALAPPDATA%\RustMouse\web`, or `~/.local/share/RustMouse/web`, where
/// only this user can read the key.
pub fn folder() -> Option<PathBuf> {
    let set = |name| std::env::var_os(name).map(PathBuf::from);
    let base = if cfg!(windows) {
        set("LOCALAPPDATA")
    } else {
        let base = set("XDG_DATA_HOME").filter(|b| b.is_absolute());
        base.or_else(|| Some(set("HOME")?.join(".local/share")))
    };
    Some(base?.join("RustMouse").join("web"))
}

/// Writes a file that only this user can read. On Windows the folder sees to
/// that.
fn write_secret(path: &Path, text: &str) -> std::io::Result<()> {
    use std::io::Write;

    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)?.write_all(text.as_bytes())
}

/// The certificates and the server's key, as PEM.
pub struct Identity {
    ca: String,
    server: String,
    key: String,
}

fn params(name: &str) -> CertificateParams {
    let mut p = CertificateParams::default();
    p.distinguished_name.push(DnType::CommonName, name);
    p.distinguished_name
        .push(DnType::OrganizationName, "RustMouse (this computer only)");
    // Clocks are set back sometimes.
    let now = OffsetDateTime::now_utc();
    p.not_before = now - Duration::days(1);
    p.not_after = now + VALID;
    p.use_authority_key_identifier_extension = true;
    p
}

impl Identity {
    /// Makes new certificates for a server at `address`.
    pub fn generate(address: Ipv4Addr) -> Result<Self, rcgen::Error> {
        let mut ca = params("RustMouse browser bridge CA");
        ca.is_ca = IsCa::Ca(BasicConstraints::Constrained(0));
        ca.key_usages = vec![KeyUsagePurpose::KeyCertSign];
        ca.name_constraints = Some(NameConstraints {
            permitted_subtrees: vec![GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix(
                address.octets(),
                32,
            ))],
            // Every name.
            excluded_subtrees: vec![GeneralSubtree::DnsName(String::new())],
        });
        let ca_key = KeyPair::generate()?;
        let ca_cert = ca.self_signed(&ca_key)?;
        let issuer = Issuer::new(ca, ca_key);

        let mut server = params("RustMouse browser bridge");
        server.subject_alt_names = vec![rcgen::SanType::IpAddress(address.into())];
        server.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        server.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        let key = KeyPair::generate()?;
        let cert = server.signed_by(&key, &issuer)?;
        Ok(Self {
            ca: ca_cert.pem(),
            server: cert.pem(),
            key: key.serialize_pem(),
        })
    }

    /// Reads what [`Self::save`] wrote.
    pub fn load(folder: &Path) -> std::io::Result<Self> {
        let read = |name| std::fs::read_to_string(folder.join(name));
        Ok(Self {
            ca: read(CA)?,
            server: read(SERVER)?,
            key: read(KEY)?,
        })
    }

    /// Keeps the certificates and the key.
    pub fn save(&self, folder: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(folder)?;
        write_secret(&folder.join(KEY), &self.key)?;
        std::fs::write(folder.join(SERVER), &self.server)?;
        std::fs::write(folder.join(CA), &self.ca)
    }

    /// Deletes what [`Self::save`] wrote.
    pub fn delete(folder: &Path) -> std::io::Result<()> {
        for name in [CA, SERVER, KEY] {
            match std::fs::remove_file(folder.join(name)) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(e),
                _ => {}
            }
        }
        Ok(())
    }

    /// The authority, for the browser to trust.
    pub fn ca(&self) -> Result<CertificateDer<'static>, Error> {
        Ok(CertificateDer::from_pem_slice(self.ca.as_bytes())?)
    }

    /// What the TLS server needs.
    pub fn server_config(&self) -> Result<Arc<rustls::ServerConfig>, Error> {
        let chain = vec![CertificateDer::from_pem_slice(self.server.as_bytes())?];
        let key = PrivateKeyDer::from_pem_slice(self.key.as_bytes())?;
        let provider = Arc::new(provider());
        let config = rustls::ServerConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(chain, key)?;
        Ok(Arc::new(config))
    }
}
