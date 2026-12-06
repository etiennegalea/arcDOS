use std::{
    env,
    error::Error,
    future::Future,
    io,
    net::SocketAddr,
    path::{Path, PathBuf},
};

use tokio::{net::TcpListener, signal};

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error + Send + Sync>> {
    tracing_subscriber::fmt().json().init();

    let mut arguments = env::args_os().skip(1);
    if let Some(command) = arguments.next() {
        if command == "hash-workspace-password" && arguments.next().is_none() {
            return hash_workspace_password();
        }
        if command != "rebuild-search" || arguments.next().is_some() {
            return Err(io::Error::other(
                "expected no arguments, rebuild-search, or hash-workspace-password",
            )
            .into());
        }
        return rebuild_search();
    }

    let bind = match env::var("ARCDOS_BIND") {
        Ok(value) => value.parse::<SocketAddr>()?,
        Err(env::VarError::NotPresent) => SocketAddr::from(([127, 0, 0, 1], 8080)),
        Err(error) => return Err(error.into()),
    };
    let web_dir = env::var_os("ARCDOS_WEB_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("apps/web/build"));
    let app = configured_app(&web_dir).await?;
    let listener = TcpListener::bind(bind).await?;
    let shutdown = shutdown_signal()?;

    tracing::info!(address = %listener.local_addr()?, "ArcDOS listening");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown)
        .await?;
    Ok(())
}

#[cfg(target_os = "linux")]
fn hash_workspace_password() -> Result<(), Box<dyn Error + Send + Sync>> {
    use std::io::Read;
    let mut password = String::new();
    io::stdin().take(258).read_to_string(&mut password)?;
    let password = password.strip_suffix('\n').unwrap_or(&password);
    let password = password.strip_suffix('\r').unwrap_or(password);
    println!("{}", arcdos_server::hash_workspace_password(password)?);
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn hash_workspace_password() -> Result<(), Box<dyn Error + Send + Sync>> {
    Err(io::Error::other("secure workspaces require Linux").into())
}

#[cfg(target_os = "linux")]
fn rebuild_search() -> Result<(), Box<dyn Error + Send + Sync>> {
    let data = env::var_os("ARCDOS_DATA_DIR")
        .ok_or_else(|| io::Error::other("ARCDOS_DATA_DIR must be set"))?;
    arcdos_server::rebuild_search(Path::new(&data))?;
    tracing::info!("Search index rebuild scheduled");
    Ok(())
}

#[cfg(not(target_os = "linux"))]
fn rebuild_search() -> Result<(), Box<dyn Error + Send + Sync>> {
    Err(io::Error::other("search indexing requires Linux").into())
}

async fn configured_app(web: &Path) -> Result<axum::Router, Box<dyn Error + Send + Sync>> {
    let flag = match env::var("ARCDOS_AUTH_ENABLED") {
        Ok(value) => Some(value),
        Err(env::VarError::NotPresent) => None,
        Err(error) => return Err(error.into()),
    };
    let enabled = authentication_enabled(flag.as_deref())?;
    const OIDC_SETTINGS: &[&str] = &[
        "ARCDOS_OIDC_ISSUER",
        "ARCDOS_OIDC_CLIENT_ID",
        "ARCDOS_OIDC_CLIENT_SECRET_FILE",
        "ARCDOS_ANDROID_ISSUER",
        "ARCDOS_ANDROID_CLIENT_ID",
        "ARCDOS_MFA_SIGNING_KEY_FILE",
        "ARCDOS_MFA_EDGE_TOKEN_FILE",
    ];
    let data = env::var_os("ARCDOS_DATA_DIR");
    let dev = env::var_os("ARCDOS_DEV_TOKEN_FILE");
    let provider = match env::var("ARCDOS_AUTH_PROVIDER") {
        Ok(value) if value == "keycloak" || value == "cloudflare" => value,
        Err(env::VarError::NotPresent) => "cloudflare".to_owned(),
        _ => {
            return Err(
                io::Error::other("ARCDOS_AUTH_PROVIDER must be keycloak or cloudflare").into(),
            );
        }
    };
    if provider != "keycloak" && OIDC_SETTINGS.iter().any(|name| env::var_os(name).is_some()) {
        return Err(io::Error::other("OIDC settings require ARCDOS_AUTH_PROVIDER=keycloak").into());
    }
    if provider == "keycloak" && !enabled {
        return Err(io::Error::other("Keycloak requires ARCDOS_AUTH_ENABLED=true").into());
    }
    match (data, dev, enabled) {
        (None, None, false) => Ok(arcdos_server::app(web)),
        (Some(_), Some(_), true) => Err(io::Error::other(
            "development token and production authentication are mutually exclusive",
        )
        .into()),
        #[cfg(target_os = "linux")]
        (Some(data), Some(token), false) => {
            arcdos_server::app_with_files(web, Path::new(&data), Path::new(&token))
        }
        #[cfg(target_os = "linux")]
        (Some(data), None, true) if provider == "keycloak" => {
            arcdos_server::app_with_keycloak(web, Path::new(&data), keycloak_config()?).await
        }
        #[cfg(target_os = "linux")]
        (Some(data), None, true) => {
            arcdos_server::app_with_cloudflare(web, Path::new(&data), cloudflare_config()?).await
        }
        #[cfg(target_os = "linux")]
        (Some(data), None, false) => arcdos_server::app_without_auth(web, Path::new(&data)),
        #[cfg(not(target_os = "linux"))]
        (Some(_), _, _) => Err(io::Error::other("the file API requires Linux").into()),
        _ => Err(io::Error::other(
            "ARCDOS_DATA_DIR is required for file access and authentication",
        )
        .into()),
    }
}

#[cfg(target_os = "linux")]
fn cloudflare_config() -> io::Result<arcdos_server::CloudflareConfig> {
    Ok(arcdos_server::CloudflareConfig {
        team_domain: required("ARCDOS_CF_ACCESS_TEAM_DOMAIN")?,
        audience: required("ARCDOS_CF_ACCESS_AUD")?,
        public_origin: required("ARCDOS_PUBLIC_ORIGIN")?,
    })
}

#[cfg(target_os = "linux")]
fn keycloak_config() -> io::Result<arcdos_server::KeycloakConfig> {
    let issuer = required("ARCDOS_OIDC_ISSUER")?;
    if !issuer.starts_with("https://") {
        return Err(io::Error::other("ARCDOS_OIDC_ISSUER must be HTTPS"));
    }
    if env::var_os("ARCDOS_ANDROID_ISSUER").is_some() {
        return Err(io::Error::other(
            "remove ARCDOS_ANDROID_ISSUER; Android shares the Keycloak realm issuer",
        ));
    }
    let android = match env::var("ARCDOS_ANDROID_CLIENT_ID") {
        Ok(client_id) if !client_id.is_empty() => Some(arcdos_auth::AndroidClientConfig {
            issuer: issuer.clone(),
            client_id,
        }),
        Ok(_) => None,
        Err(env::VarError::NotPresent) => None,
        Err(error) => return Err(io::Error::other(error)),
    };
    let mfa_secrets = match (
        env::var_os("ARCDOS_MFA_SIGNING_KEY_FILE"),
        env::var_os("ARCDOS_MFA_EDGE_TOKEN_FILE"),
    ) {
        (None, None) => None,
        (Some(signing_key), Some(edge_token)) => Some(arcdos_server::MfaSecretFiles {
            signing_key: PathBuf::from(signing_key),
            edge_token: PathBuf::from(edge_token),
        }),
        _ => return Err(io::Error::other("set both ArcDOS MFA secret files")),
    };
    Ok(arcdos_server::KeycloakConfig {
        issuer,
        public_origin: required("ARCDOS_PUBLIC_ORIGIN")?,
        client_id: required("ARCDOS_OIDC_CLIENT_ID")?,
        client_secret_file: PathBuf::from(required("ARCDOS_OIDC_CLIENT_SECRET_FILE")?),
        android,
        mfa_secrets,
    })
}

#[cfg(target_os = "linux")]
fn required(name: &str) -> io::Result<String> {
    env::var(name)
        .ok()
        .filter(|value| !value.is_empty())
        .ok_or_else(|| io::Error::other(format!("{name} must be set")))
}

fn authentication_enabled(value: Option<&str>) -> io::Result<bool> {
    match value {
        None | Some("false") => Ok(false),
        Some("true") => Ok(true),
        _ => Err(io::Error::other(
            "ARCDOS_AUTH_ENABLED must be true or false",
        )),
    }
}

fn shutdown_signal() -> io::Result<impl Future<Output = ()>> {
    #[cfg(unix)]
    let mut terminate = signal::unix::signal(signal::unix::SignalKind::terminate())?;

    Ok(async move {
        #[cfg(unix)]
        tokio::select! {
            _ = ctrl_c() => {},
            _ = terminate.recv() => {},
        }

        #[cfg(not(unix))]
        ctrl_c().await;

        tracing::info!("ArcDOS shutting down");
    })
}

async fn ctrl_c() {
    if let Err(error) = signal::ctrl_c().await {
        tracing::error!(%error, "Could not wait for Ctrl+C");
    }
}

#[cfg(test)]
mod tests {
    use super::authentication_enabled;

    #[test]
    fn authentication_flag_defaults_off_and_rejects_typos() {
        assert!(!authentication_enabled(None).unwrap());
        assert!(!authentication_enabled(Some("false")).unwrap());
        assert!(authentication_enabled(Some("true")).unwrap());
        for value in ["", "flase", "0", "1", "TRUE"] {
            assert!(authentication_enabled(Some(value)).is_err());
        }
    }
}
