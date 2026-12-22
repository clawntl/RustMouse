//! The current user's trusted certificate authorities.
//!
//! Browsers take them from Windows. Windows itself asks the user before it
//! adds one or deletes one.

use std::io;
use std::ptr::{null, null_mut};

use rustls_pki::CertificateDer;
use tokio_rustls::rustls::pki_types as rustls_pki;
use windows_sys::Win32::Security::Cryptography::{
    CERT_FIND_EXISTING, CERT_STORE_ADD_REPLACE_EXISTING, CertAddEncodedCertificateToStore,
    CertCloseStore, CertCreateCertificateContext, CertDeleteCertificateFromStore,
    CertFindCertificateInStore, CertFreeCertificateContext, CertOpenSystemStoreW, HCERTSTORE,
    X509_ASN_ENCODING,
};

struct Store(HCERTSTORE);

impl Store {
    fn open() -> io::Result<Self> {
        let name: Vec<u16> = "ROOT\0".encode_utf16().collect();
        // SAFETY: a NUL-terminated name.
        let store = unsafe { CertOpenSystemStoreW(0, name.as_ptr()) };
        if store.is_null() {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(store))
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        // SAFETY: an open store, closed once.
        unsafe { CertCloseStore(self.0, 0) };
    }
}

fn length(certificate: &CertificateDer<'_>) -> u32 {
    u32::try_from(certificate.len()).expect("a small certificate")
}

/// Trusts an authority. Windows shows the user a question; an error if the
/// answer is no.
pub fn add(authority: &CertificateDer<'_>) -> io::Result<()> {
    let store = Store::open()?;
    // SAFETY: an open store and a certificate with its length.
    let done = unsafe {
        CertAddEncodedCertificateToStore(
            store.0,
            X509_ASN_ENCODING,
            authority.as_ptr(),
            length(authority),
            CERT_STORE_ADD_REPLACE_EXISTING,
            null_mut(),
        )
    };
    if done == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Stops trusting an authority. False if it was not trusted.
pub fn remove(authority: &CertificateDer<'_>) -> io::Result<bool> {
    let store = Store::open()?;
    // SAFETY: a certificate with its length; an open store. The found
    // context is freed by CertDeleteCertificateFromStore, also when that
    // fails.
    unsafe {
        let wanted =
            CertCreateCertificateContext(X509_ASN_ENCODING, authority.as_ptr(), length(authority));
        if wanted.is_null() {
            return Err(io::Error::last_os_error());
        }
        let found = CertFindCertificateInStore(
            store.0,
            X509_ASN_ENCODING,
            0,
            CERT_FIND_EXISTING,
            wanted.cast(),
            null(),
        );
        CertFreeCertificateContext(wanted);
        if found.is_null() {
            return Ok(false);
        }
        if CertDeleteCertificateFromStore(found) == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(true)
}
