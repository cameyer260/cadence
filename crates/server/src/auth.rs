use crate::*;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
use ring::signature::{RSA_PKCS1_2048_8192_SHA256, RsaPublicKeyComponents};
use std::time::Instant;

pub struct Access {
    issuer: String,
    audience: String,
    keys: tokio::sync::Mutex<Option<(Instant, Value)>>,
}
impl Access {
    pub fn configure(local: bool) -> Result<Option<Self>> {
        if local {
            return Ok(None);
        }
        let team = std::env::var("CF_TEAM")?;
        let audience = std::env::var("CF_AUD")?;
        ensure!(
            !team.is_empty()
                && team.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
                && !audience.trim().is_empty(),
            "invalid Cloudflare configuration"
        );
        Ok(Some(Self {
            issuer: format!("https://{team}.cloudflareaccess.com"),
            audience,
            keys: Default::default(),
        }))
    }
    async fn verify(&self, client: &reqwest::Client, token: &str) -> Result<()> {
        let (body, sig) = token.rsplit_once('.').context("signature")?;
        let (head, payload) = body.split_once('.').context("payload")?;
        let header: Value = serde_json::from_slice(&B64.decode(head)?)?;
        let kid = header["kid"].as_str().context("kid")?;
        ensure!(header["alg"] == "RS256", "invalid algorithm");
        let mut cache = self.keys.lock().await;
        if cache
            .as_ref()
            .is_none_or(|(time, _)| time.elapsed().as_secs() > 3600)
        {
            let v = client
                .get(format!("{}/cdn-cgi/access/certs", self.issuer))
                .timeout(Duration::from_secs(10))
                .send()
                .await?
                .error_for_status()?
                .json::<Value>()
                .await?;
            *cache = Some((Instant::now(), v));
        }
        let key = cache.as_ref().unwrap().1["keys"]
            .as_array()
            .context("keys")?
            .iter()
            .find(|k| k["kid"] == kid && k["kty"] == "RSA")
            .context("unknown key")?;
        let decode = |name: &str| -> Result<Vec<u8>> {
            Ok(B64.decode(key[name].as_str().context("component")?)?)
        };
        RsaPublicKeyComponents {
            n: decode("n")?,
            e: decode("e")?,
        }
        .verify(
            &RSA_PKCS1_2048_8192_SHA256,
            body.as_bytes(),
            &B64.decode(sig)?,
        )
        .map_err(|_| anyhow::anyhow!("bad signature"))?;
        let v: Value = serde_json::from_slice(&B64.decode(payload)?)?;
        ensure!(
            v["iss"] == self.issuer
                && v["aud"]
                    .as_array()
                    .is_some_and(|a| a.iter().any(|s| s == &self.audience))
                && v["exp"].as_i64().unwrap_or(0) > epoch()
                && v["nbf"].as_i64().unwrap_or_default() <= epoch(),
            "invalid claims"
        );
        Ok(())
    }
}
pub async fn guard(
    State(app): State<App>,
    req: axum::extract::Request,
    next: axum::middleware::Next,
) -> Response {
    let h = req.headers();
    if !req.method().is_safe() && !h.contains_key("x-device-name") {
        return StatusCode::FORBIDDEN.into_response();
    }
    if let Some(access) = &app.access {
        let jwt = h
            .get("cf-access-jwt-assertion")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if access.verify(&app.client, jwt).await.is_err() {
            return StatusCode::UNAUTHORIZED.into_response();
        }
    }
    let mut res = next.run(req).await;
    let h = res.headers_mut();
    h.insert(
        "x-content-type-options",
        HeaderValue::from_static("nosniff"),
    );
    h.insert("referrer-policy", HeaderValue::from_static("no-referrer"));
    h.insert(
        "cache-control",
        HeaderValue::from_static("private, no-cache"),
    );
    h.insert("content-security-policy",HeaderValue::from_static("default-src 'self'; script-src 'self' 'wasm-unsafe-eval'; style-src 'self' 'unsafe-inline'; worker-src 'self' blob:; frame-src 'self' blob:; img-src 'self' data: blob:; font-src 'self' data: blob:; media-src 'self' blob:; object-src 'none'; frame-ancestors 'none'; base-uri 'self'"));
    res
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;
    #[tokio::test]
    async fn accepts_only_signed_current_application_tokens() {
        // Ephemeral signing key. No real Access assertions or network traffic.
        let dir = tempfile::tempdir().unwrap();
        let openssl = |args: &[&str]| {
            let out = Command::new("openssl")
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap();
            assert!(out.status.success());
            out.stdout
        };
        openssl(&["genrsa", "-out", "key", "2048"]);
        let modulus =
            String::from_utf8(openssl(&["rsa", "-in", "key", "-noout", "-modulus"])).unwrap();
        let hex = modulus.trim().split_once('=').unwrap().1;
        let n = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect::<Vec<_>>();
        let jwks = json!({"keys":[{"kid":"test","kty":"RSA","n":B64.encode(n),"e":"AQAB"}]});
        let verifier = Access {
            issuer: "issuer".into(),
            audience: "books".into(),
            keys: tokio::sync::Mutex::new(Some((Instant::now(), jwks))),
        };
        let client = reqwest::Client::new();
        for (aud, exp, ok) in [
            ("books", epoch() + 3600, true),
            ("other", epoch() + 3600, false),
            ("books", epoch() - 100, false),
        ] {
            let head = B64.encode(json!({"alg":"RS256","kid":"test"}).to_string());
            let payload = B64.encode(json!({"iss":"issuer","exp":exp,"aud":[aud]}).to_string());
            let body = format!("{head}.{payload}");
            fs::write(dir.path().join("body"), &body).unwrap();
            let sig = B64.encode(openssl(&["dgst", "-sha256", "-sign", "key", "body"]));
            let token = format!("{body}.{sig}");
            assert_eq!(verifier.verify(&client, &token).await.is_ok(), ok);
            assert!(
                verifier
                    .verify(&client, &format!("{token}x"))
                    .await
                    .is_err()
            );
        }
    }
}
