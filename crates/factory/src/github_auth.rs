use std::collections::HashMap;
use std::io::Write;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use base64::Engine as _;
use ring::aead::{self, LessSafeKey, Nonce, UnboundKey, CHACHA20_POLY1305};
use ring::rand::{SecureRandom, SystemRandom};
use tf_github::UserTokens;
use tf_web::{GithubLoginError, Login, LoginResult, PasswordLogin};

use super::{env, env_or, read_secret, Config};

pub struct UserTokenStore {
    path: PathBuf,
    key: [u8; 32],
    entries: Mutex<HashMap<String, String>>,
}

impl UserTokenStore {
    fn new(path: PathBuf, client_secret: &str) -> Self {
        let mut material = b"tiny-factory github user tokens v1\0".to_vec();
        material.extend_from_slice(client_secret.as_bytes());
        let digest = ring::digest::digest(&ring::digest::SHA256, &material);
        let mut key = [0u8; 32];
        key.copy_from_slice(digest.as_ref());
        let entries = std::fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<HashMap<String, String>>(&text).ok())
            .unwrap_or_default();
        Self {
            path,
            key,
            entries: Mutex::new(entries),
        }
    }

    fn encrypt(&self, plain: &[u8]) -> Result<String, String> {
        let unbound = UnboundKey::new(&CHACHA20_POLY1305, &self.key)
            .map_err(|_| "Could not protect the GitHub sign-in.".to_string())?;
        let key = LessSafeKey::new(unbound);
        let mut nonce_bytes = [0u8; 12];
        SystemRandom::new()
            .fill(&mut nonce_bytes)
            .map_err(|_| "Could not protect the GitHub sign-in.".to_string())?;
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut data = plain.to_vec();
        key.seal_in_place_append_tag(nonce, aead::Aad::empty(), &mut data)
            .map_err(|_| "Could not protect the GitHub sign-in.".to_string())?;
        let mut blob = nonce_bytes.to_vec();
        blob.extend_from_slice(&data);
        Ok(base64::engine::general_purpose::STANDARD.encode(blob))
    }

    fn decrypt(&self, encoded: &str) -> Result<Vec<u8>, String> {
        let blob = base64::engine::general_purpose::STANDARD
            .decode(encoded.as_bytes())
            .map_err(|_| "Could not read the GitHub sign-in.".to_string())?;
        if blob.len() < 12 {
            return Err("Could not read the GitHub sign-in.".to_string());
        }
        let mut nonce_bytes = [0u8; 12];
        nonce_bytes.copy_from_slice(&blob[..12]);
        let unbound = UnboundKey::new(&CHACHA20_POLY1305, &self.key)
            .map_err(|_| "Could not read the GitHub sign-in.".to_string())?;
        let key = LessSafeKey::new(unbound);
        let nonce = Nonce::assume_unique_for_key(nonce_bytes);
        let mut data = blob[12..].to_vec();
        let plain = key
            .open_in_place(nonce, aead::Aad::empty(), &mut data)
            .map_err(|_| "Could not read the GitHub sign-in.".to_string())?;
        Ok(plain.to_vec())
    }

    fn persist(&self, map: &HashMap<String, String>) -> Result<(), String> {
        if let Some(dir) = self.path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let text = serde_json::to_string(map)
            .map_err(|_| "Could not save the GitHub sign-in.".to_string())?;
        let tmp = self.path.with_extension("tmp");
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)
            .map_err(|_| "Could not save the GitHub sign-in.".to_string())?;
        file.write_all(text.as_bytes())
            .map_err(|_| "Could not save the GitHub sign-in.".to_string())?;
        let _ = file.sync_all();
        std::fs::rename(&tmp, &self.path)
            .map_err(|_| "Could not save the GitHub sign-in.".to_string())?;
        Ok(())
    }

    pub fn save(&self, login: &str, tokens: &UserTokens) -> Result<(), String> {
        let plain = serde_json::to_vec(tokens)
            .map_err(|_| "Could not save the GitHub sign-in.".to_string())?;
        let encrypted = self.encrypt(&plain)?;
        let mut map = self.entries.lock().unwrap();
        map.insert(login.to_ascii_lowercase(), encrypted);
        self.persist(&map)
    }

    pub fn load(&self, login: &str) -> Option<UserTokens> {
        let encoded = {
            let map = self.entries.lock().unwrap();
            map.get(&login.to_ascii_lowercase()).cloned()?
        };
        let plain = self.decrypt(&encoded).ok()?;
        serde_json::from_slice(&plain).ok()
    }

    pub fn delete(&self, login: &str) {
        let mut map = self.entries.lock().unwrap();
        if map.remove(&login.to_ascii_lowercase()).is_some() {
            let _ = self.persist(&map);
        }
    }
}

pub struct OAuthRuntime {
    client_id: String,
    client_secret: String,
    redirect_uri: String,
    allowed: Vec<String>,
    api_base: String,
    repo: String,
    tokens: Arc<UserTokenStore>,
}

impl OAuthRuntime {
    pub fn from_parts(
        client_id: impl Into<String>,
        client_secret: impl Into<String>,
        public_url: impl Into<String>,
        allowed: Vec<String>,
        api_base: impl Into<String>,
        repo: impl Into<String>,
        data_dir: &Path,
    ) -> Result<Arc<Self>, String> {
        let client_id = client_id.into().trim().to_string();
        let client_secret = client_secret.into().trim().to_string();
        let public_url = public_url.into().trim().trim_end_matches('/').to_string();
        if client_id.is_empty() || client_secret.is_empty() || public_url.is_empty() {
            return Err("GitHub login is not configured.".into());
        }
        let redirect_uri = format!("{}/auth/github/callback", public_url);
        let tokens = Arc::new(UserTokenStore::new(
            data_dir.join("github-user-tokens.json"),
            &client_secret,
        ));
        Ok(Arc::new(Self {
            client_id,
            client_secret,
            redirect_uri,
            allowed,
            api_base: api_base.into(),
            repo: repo.into(),
            tokens,
        }))
    }

    #[cfg(test)]
    pub fn tokens(&self) -> &Arc<UserTokenStore> {
        &self.tokens
    }

    fn github(&self) -> Result<tf_github::GitHub, String> {
        let (owner, name) = self
            .repo
            .split_once('/')
            .ok_or_else(|| "GitHub login is not configured.".to_string())?;
        tf_github::GitHub::new(&self.api_base, owner, name, "", 0, "")
            .map_err(|_| "GitHub login is not configured.".to_string())
    }

    fn login_error(e: tf_github::Error) -> GithubLoginError {
        let text = e.to_string().replace(['\r', '\n'], " ");
        let text = text.trim();
        if text.is_empty() {
            GithubLoginError::Refused("GitHub sign-in could not be completed.".into())
        } else {
            GithubLoginError::Refused(text.to_string())
        }
    }

    pub async fn exchange_and_store(
        &self,
        code: &str,
        code_verifier: &str,
    ) -> Result<String, GithubLoginError> {
        let gh = self.github().map_err(GithubLoginError::Refused)?;
        let tokens = gh
            .exchange_oauth_code(
                &self.client_id,
                &self.client_secret,
                code,
                code_verifier,
                &self.redirect_uri,
            )
            .await
            .map_err(Self::login_error)?;
        let login = gh
            .user_login_for_token(&tokens.access_token)
            .await
            .map_err(Self::login_error)?;
        if !self
            .allowed
            .iter()
            .any(|a| a.trim().eq_ignore_ascii_case(&login))
        {
            self.tokens.delete(&login);
            drop(tokens);
            return Err(GithubLoginError::NotAllowed);
        }
        self.tokens
            .save(&login, &tokens)
            .map_err(GithubLoginError::Refused)?;
        Ok(login)
    }

    pub async fn access_token(&self, login: &str) -> Result<Option<String>, String> {
        let Some(tokens) = self.tokens.load(login) else {
            return Ok(None);
        };
        let now = tf_core::engine::now_unix();
        if tokens.expires_at > 0 && tokens.expires_at <= now + 60 {
            if tokens.refresh_token.is_empty()
                || (tokens.refresh_expires_at > 0 && tokens.refresh_expires_at <= now)
            {
                self.tokens.delete(login);
                return Err("The GitHub sign-in expired. Sign in again.".into());
            }
            let gh = self.github()?;
            match gh
                .refresh_oauth_token(&self.client_id, &self.client_secret, &tokens)
                .await
            {
                Ok(fresh) => {
                    self.tokens.save(login, &fresh)?;
                    return Ok(Some(fresh.access_token));
                }
                Err(_) => {
                    self.tokens.delete(login);
                    return Err("The GitHub sign-in expired. Sign in again.".into());
                }
            }
        }
        Ok(Some(tokens.access_token))
    }

    pub async fn post_comment_as(
        &self,
        login: &str,
        number: u64,
        body: &str,
    ) -> Result<Option<tf_github::Comment>, String> {
        let Some(token) = self.access_token(login).await? else {
            return Ok(None);
        };
        let gh = self.github()?;
        match gh.post_comment_as_token(number, &token, body).await {
            Ok(c) => Ok(Some(c)),
            Err(e) => {
                let auth_failed = matches!(
                    e,
                    tf_github::Error::Api {
                        status: 401 | 403,
                        ..
                    }
                );
                if auth_failed {
                    self.tokens.delete(login);
                    Err("The GitHub sign-in expired. Sign in again.".into())
                } else {
                    Err(e.to_string())
                }
            }
        }
    }

    pub fn delete_tokens(&self, login: &str) {
        self.tokens.delete(login);
    }
}

pub fn oauth_runtime(cfg: &Config) -> Option<Arc<OAuthRuntime>> {
    let client_id = env(&["TF_GITHUB_CLIENT_ID"])?;
    let public_url = env(&["TF_PUBLIC_URL"])?;
    let client_secret = read_secret(&cfg.secrets_dir, "github-client-secret")
        .filter(|s| !s.is_empty())?;
    OAuthRuntime::from_parts(
        client_id,
        client_secret,
        public_url,
        cfg.allowed.clone(),
        env_or(&["TF_GITHUB_API"], "https://api.github.com"),
        cfg.repo.clone(),
        &cfg.data_dir,
    )
    .ok()
}

pub struct GitHubLogin {
    password: PasswordLogin,
    oauth: Option<Arc<OAuthRuntime>>,
}

impl GitHubLogin {
    pub fn new(password: PasswordLogin, oauth: Option<Arc<OAuthRuntime>>) -> Self {
        Self { password, oauth }
    }
}

#[async_trait]
impl Login for GitHubLogin {
    async fn authenticate(&self, username: &str, password: &str) -> LoginResult {
        self.password.authenticate(username, password).await
    }

    fn github_enabled(&self) -> bool {
        self.oauth.is_some()
    }

    async fn github_authorize_url(
        &self,
        state: &str,
        code_challenge: &str,
    ) -> Result<String, String> {
        let oauth = self
            .oauth
            .as_ref()
            .ok_or_else(|| "GitHub login is not configured.".to_string())?;
        let gh = oauth.github()?;
        Ok(gh.oauth_authorize_url(
            &oauth.client_id,
            &oauth.redirect_uri,
            state,
            code_challenge,
        ))
    }

    async fn github_exchange(
        &self,
        code: &str,
        code_verifier: &str,
    ) -> Result<String, GithubLoginError> {
        let oauth = self
            .oauth
            .as_ref()
            .ok_or_else(|| GithubLoginError::Refused("GitHub login is not configured.".into()))?;
        oauth.exchange_and_store(code, code_verifier).await
    }

    async fn github_sign_out(&self, login: &str) {
        if let Some(oauth) = &self.oauth {
            oauth.delete_tokens(login);
        }
    }
}
