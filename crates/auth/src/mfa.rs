//! Short-lived country assertion exchanged between the ArcDOS ingress and Keycloak.

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use subtle::ConstantTimeEq;

pub const PARAMETER: &str = "arcdos_mfa";

pub struct Signer {
    key: [u8; 32],
    edge_token: [u8; 32],
}

impl Signer {
    pub fn from_secrets(key: &str, edge_token: &str) -> Option<Self> {
        let decode = |value| URL_SAFE_NO_PAD.decode(value).ok()?.try_into().ok();
        let key = decode(key)?;
        let edge_token = decode(edge_token)?;
        (key != edge_token).then_some(Self { key, edge_token })
    }

    pub fn trusted_country<'a>(&self, marker: &str, country: Option<&'a str>) -> Option<&'a str> {
        let mut token = [0; 33];
        if marker.len() != 43
            || URL_SAFE_NO_PAD.decode_slice(marker, &mut token).ok()? != 32
            || !bool::from(token[..32].ct_eq(&self.edge_token))
        {
            return None;
        }
        Some(
            country
                .filter(|value| {
                    value.len() == 2
                        && value.bytes().all(|byte| byte.is_ascii_uppercase())
                        && *value != "XX"
                })
                .unwrap_or("-"),
        )
    }

    pub fn proof(
        &self,
        issuer: &str,
        client_id: &str,
        state: &str,
        challenge: &str,
        country: &str,
        issued: u64,
    ) -> String {
        let payload = format!(
            "arcdos-country-v1\n{issuer}\n{client_id}\n{state}\n{challenge}\n{issued}\n{country}"
        );
        let mut mac = Hmac::<Sha256>::new_from_slice(&self.key).expect("HMAC accepts any key size");
        mac.update(payload.as_bytes());
        let signature = URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes());
        format!("{issued}.{country}.{signature}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_verified_ingress_can_supply_country_or_unknown() {
        let key = URL_SAFE_NO_PAD.encode([1; 32]);
        let marker = URL_SAFE_NO_PAD.encode([2; 32]);
        let signer = Signer::from_secrets(&key, &marker).unwrap();
        assert!(Signer::from_secrets(&key, &key).is_none());
        assert_eq!(signer.trusted_country(&key, Some("NL")), None);
        assert_eq!(signer.trusted_country(&marker, Some("NL")), Some("NL"));
        for country in [None, Some("XX"), Some("T1"), Some("NL,US")] {
            assert_eq!(signer.trusted_country(&marker, country), Some("-"));
        }
    }

    #[test]
    fn proof_matches_the_keycloak_wire_format() {
        let signer = Signer {
            key: [1; 32],
            edge_token: [2; 32],
        };
        assert_eq!(
            signer.proof(
                "https://id.test/realms/test",
                "arcdos-web",
                "state",
                "challenge",
                "NL",
                42
            ),
            "42.NL.Kfx-lqVrXACtyZGXG5LJZ-HOjhNaNYjwT0j0Metwx_4"
        );
    }
}
