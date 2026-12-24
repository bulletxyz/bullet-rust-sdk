use std::fmt;
use std::sync::{Arc, Mutex};

use reqwest::Request;
use reqwest::header::{AUTHORIZATION, HeaderValue, InvalidHeaderValue};
use web_time::{SystemTime, UNIX_EPOCH};

use crate::Keypair;

/// Matches `bullet_auth::MAX_TOKEN_TTL_SECS`.
pub(crate) const TOKEN_TTL_SECS: i64 = 900;
pub(crate) const REFRESH_MARGIN_SECS: i64 = 60;

struct CachedToken {
    header: String,
    expires_at_secs: i64,
}

struct AuthTokenInner {
    keypair: Keypair,
    network: String,
    cached: Mutex<Option<CachedToken>>,
}

/// Thread-safe cache of self-signed `Authorization: Bullet ...` headers.
#[derive(Clone)]
pub(crate) struct AuthTokenCache {
    inner: Arc<AuthTokenInner>,
}

impl AuthTokenCache {
    pub(crate) fn new(keypair: Keypair, network: impl Into<String>) -> Self {
        Self {
            inner: Arc::new(AuthTokenInner {
                keypair,
                network: network.into(),
                cached: Mutex::new(None),
            }),
        }
    }

    pub(crate) fn header(&self) -> String {
        let mut guard = self.inner.cached.lock().unwrap_or_else(|e| e.into_inner());
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        self.header_locked(&mut guard, i64::try_from(now_secs).unwrap_or(i64::MAX))
    }

    #[cfg(test)]
    pub(crate) fn header_at(&self, now_secs: i64) -> String {
        let mut guard = self.inner.cached.lock().unwrap_or_else(|e| e.into_inner());
        self.header_locked(&mut guard, now_secs)
    }

    fn header_locked(&self, guard: &mut Option<CachedToken>, now_secs: i64) -> String {
        if let Some(cached) = guard.as_ref()
            && cached.expires_at_secs.saturating_sub(REFRESH_MARGIN_SECS) > now_secs
            && cached.expires_at_secs <= now_secs.saturating_add(TOKEN_TTL_SECS)
        {
            return cached.header.clone();
        }
        let expires_at_secs = now_secs.saturating_add(TOKEN_TTL_SECS);
        let header = self
            .inner
            .keypair
            .auth_header(&self.inner.network, expires_at_secs);
        *guard = Some(CachedToken {
            header: header.clone(),
            expires_at_secs,
        });
        header
    }

    #[cfg(test)]
    pub(crate) fn network(&self) -> &str {
        &self.inner.network
    }
}

impl fmt::Debug for AuthTokenCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthTokenCache")
            .field("network", &self.inner.network)
            .finish_non_exhaustive()
    }
}

/// Inner state passed to the generated Progenitor REST client.
#[derive(Clone, Debug, Default)]
pub struct RestAuth(Option<AuthTokenCache>);

impl RestAuth {
    pub(crate) fn new(cache: Option<AuthTokenCache>) -> Self {
        Self(cache)
    }
}

/// Progenitor async pre-hook that attaches a cached `Authorization: Bullet ...` header.
pub async fn attach_auth_header(
    auth: &RestAuth,
    req: &mut Request,
) -> Result<(), InvalidHeaderValue> {
    if req.headers().contains_key(AUTHORIZATION) {
        return Ok(());
    }
    if let Some(cache) = &auth.0 {
        let mut value = HeaderValue::from_str(&cache.header())?;
        value.set_sensitive(true);
        req.headers_mut().insert(AUTHORIZATION, value);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use reqwest::Method;
    use url::Url;

    use super::*;

    fn test_cache() -> AuthTokenCache {
        AuthTokenCache::new(Keypair::from_bytes([7u8; 32]), "testnet")
    }

    #[test]
    fn caches_until_refresh_margin_and_refreshes_on_expiry_or_rollback() {
        let cache = test_cache();
        assert_eq!(cache.network(), "testnet");

        let t0 = 1_700_000_000;
        let first = cache.header_at(t0);
        // Reused strictly before the refresh margin window opens.
        let before_margin = t0 + TOKEN_TTL_SECS - REFRESH_MARGIN_SECS - 1;
        assert_eq!(cache.header_at(before_margin), first);

        // Refreshed once remaining lifetime hits the margin.
        let at_margin = t0 + TOKEN_TTL_SECS - REFRESH_MARGIN_SECS;
        let refreshed = cache.header_at(at_margin);
        assert_ne!(refreshed, first);
        assert!(refreshed.contains(&format!(".{}.", at_margin + TOKEN_TTL_SECS)));

        // Refreshed if the wall clock jumps backward past max TTL.
        let rolled_back = cache.header_at(at_margin - 5);
        assert_ne!(rolled_back, refreshed);
        assert!(rolled_back.contains(&format!(".{}.", at_margin - 5 + TOKEN_TTL_SECS)));
    }

    #[tokio::test]
    async fn attach_auth_header_sets_header_and_preserves_override() {
        let url = Url::parse("https://example.com/fapi/v1/time").unwrap();

        let mut req_none = Request::new(Method::GET, url.clone());
        attach_auth_header(&RestAuth::default(), &mut req_none)
            .await
            .unwrap();
        assert!(!req_none.headers().contains_key(AUTHORIZATION));

        let auth = RestAuth::new(Some(test_cache()));
        let mut req = Request::new(Method::GET, url.clone());
        attach_auth_header(&auth, &mut req).await.unwrap();
        let header = req.headers().get(AUTHORIZATION).unwrap();
        assert!(header.is_sensitive());
        let value = header.to_str().unwrap();
        assert!(value.starts_with("Bullet "));

        let mut req_custom = Request::new(Method::GET, url);
        req_custom
            .headers_mut()
            .insert(AUTHORIZATION, HeaderValue::from_static("Bearer custom"));
        attach_auth_header(&auth, &mut req_custom).await.unwrap();
        assert_eq!(
            req_custom.headers().get(AUTHORIZATION).unwrap(),
            "Bearer custom"
        );
    }
}
