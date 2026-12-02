//! Cloudflare Access verification, with the former Authentik integration shelved.

pub mod cloudflare;
#[cfg(feature = "authentik")]
mod oidc;
#[cfg(feature = "authentik")]
pub mod session;

#[cfg(feature = "authentik")]
pub use oidc::{
    AndroidClientConfig, Authenticated, Identity, LoginFlow, OidcConfig, OidcError, OidcProvider,
};
