//! A throwaway certificate authority per federation run.
//!
//! The servers of [`crate::Stack::Federation`] check each other's
//! certificates like any federating server. They trust this CA and nothing
//! else of ours: no verification is switched off.

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa,
    Issuer, KeyPair, KeyUsagePurpose,
};

use crate::{Error, Result};

/// PEM certificate and private key of one server.
#[derive(Clone, Debug)]
pub struct Leaf {
    pub cert_pem: String,
    pub key_pem: String,
}

/// The CA certificate and a leaf certificate per server name.
pub struct Pki {
    pub ca_pem: String,
    pub synapse: Leaf,
    pub conduit: Leaf,
}

fn err(e: rcgen::Error) -> Error {
    Error::Other(format!("generating test certificates: {e}"))
}

impl Pki {
    /// A fresh CA with leaves for `synapse_name` and `conduit_name`, each
    /// valid for its own name as a DNS SAN.
    pub fn generate(synapse_name: &str, conduit_name: &str) -> Result<Pki> {
        let ca_key = KeyPair::generate().map_err(err)?;
        let mut ca_params = CertificateParams::new(Vec::<String>::new()).map_err(err)?;
        let mut dn = DistinguishedName::new();
        dn.push(DnType::CommonName, "gacast testbed CA");
        ca_params.distinguished_name = dn;
        ca_params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        ca_params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        let ca_cert = ca_params.self_signed(&ca_key).map_err(err)?;
        let issuer = Issuer::new(ca_params, ca_key);

        let leaf = |name: &str| -> Result<Leaf> {
            let key = KeyPair::generate().map_err(err)?;
            let mut params = CertificateParams::new(vec![name.to_string()]).map_err(err)?;
            let mut dn = DistinguishedName::new();
            dn.push(DnType::CommonName, name);
            params.distinguished_name = dn;
            params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
            params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
            let cert = params.signed_by(&key, &issuer).map_err(err)?;
            Ok(Leaf {
                cert_pem: cert.pem(),
                key_pem: key.serialize_pem(),
            })
        };
        Ok(Pki {
            ca_pem: ca_cert.pem(),
            synapse: leaf(synapse_name)?,
            conduit: leaf(conduit_name)?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_a_ca_and_two_leaves() {
        let p = Pki::generate("synapse.test", "conduit.test").unwrap();
        assert!(p.ca_pem.starts_with("-----BEGIN CERTIFICATE-----"));
        assert!(
            p.synapse
                .cert_pem
                .starts_with("-----BEGIN CERTIFICATE-----")
        );
        assert!(p.conduit.key_pem.contains("PRIVATE KEY"));
        assert_ne!(p.synapse.cert_pem, p.conduit.cert_pem);
        // A second run has its own CA.
        let q = Pki::generate("synapse.test", "conduit.test").unwrap();
        assert_ne!(p.ca_pem, q.ca_pem);
    }
}
