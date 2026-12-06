//! Cloudflare Access verification and OIDC login and session primitives.

pub mod cloudflare;
#[cfg(feature = "oidc")]
pub mod mfa;
#[cfg(feature = "oidc")]
mod oidc;
#[cfg(feature = "oidc")]
pub mod session;

#[cfg(feature = "oidc")]
pub use oidc::{
    AndroidClientConfig, Authenticated, Identity, LoginFlow, OidcConfig, OidcError, OidcProvider,
    Refreshed,
};
