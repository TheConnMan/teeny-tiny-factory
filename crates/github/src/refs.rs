use super::*;

impl GitHub {
    pub async fn default_head(&self) -> Result<String, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let kind = *self.default_head_kind.lock().unwrap();
        for (k, path, field) in [
            (1, "git/ref/heads", "/object/sha"),
            (2, "branches", "/commit/sha"),
            (3, "commits", "/sha"),
        ] {
            if kind != 0 && kind != k {
                continue;
            }
            let url = self.repo(&format!("{path}/{}", enc(&default)));
            let value = match self.get_cached(&url, &token).await {
                Ok((v, _)) => v,
                Err(Error::Api { status: 404, .. }) => continue,
                Err(e) => return Err(e),
            };
            let sha = value.pointer(field).and_then(as_str).or_else(|| value["sha"].as_str());
            if let Some(sha) = sha.filter(|s| !s.is_empty()) {
                *self.default_head_kind.lock().unwrap() = k;
                return Ok(sha.into());
            }
        }
        Err(Error::Invalid("GitHub did not return the default branch head".into()))
    }

    pub async fn own_login(&self) -> Result<String, Error> {
        let token = self.installation_token().await?;
        Ok(self.bot_identity(&token).await?.login)
    }

    pub async fn base_branch(&self) -> Result<String, Error> {
        let token = self.installation_token().await?;
        self.default_branch(&token).await
    }

    pub async fn head_by(&self, sha: &str) -> Result<String, Error> {
        if sha.is_empty() {
            return Ok(String::new());
        }
        let token = self.installation_token().await?;
        let bot = self.bot_identity(&token).await?;
        let url = self.repo(&format!("commits/{}", enc(sha)));
        let value = match self.get_cached(&url, &token).await {
            Ok((value, _)) => value,
            Err(_) => return Ok(String::new()),
        };
        let fields: Vec<_> = ["/author/login", "/commit/author/name", "/commit/author/email"]
            .iter().filter_map(|p| value.pointer(p)?.as_str()).collect();
        if fields.is_empty() {
            return Ok(String::new());
        }
        let login = bot.login.to_ascii_lowercase();
        let email = bot.email.to_ascii_lowercase();
        let ours = fields.iter().any(|f| {
            let low = f.to_ascii_lowercase();
            low == login
                || low == email
                || low.ends_with(&format!("+{login}@users.noreply.github.com"))
                || low == "tiny-factory[bot]"
        });
        Ok(if ours { "factory" } else { "other" }.to_string())
    }
}
