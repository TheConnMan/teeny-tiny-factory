use super::*;

impl GitHub {
    pub async fn default_head(&self) -> Result<String, Error> {
        let token = self.installation_token().await?;
        let default = self.default_branch(&token).await?;
        let kind = *self.default_head_kind.lock().unwrap();
        let urls = [
            (
                1u8,
                self.api_url(&format!(
                    "repos/{}/{}/git/ref/heads/{}",
                    enc(&self.owner),
                    enc(&self.name),
                    enc(&default)
                )),
            ),
            (
                2u8,
                self.api_url(&format!(
                    "repos/{}/{}/branches/{}",
                    enc(&self.owner),
                    enc(&self.name),
                    enc(&default)
                )),
            ),
            (
                3u8,
                self.api_url(&format!(
                    "repos/{}/{}/commits/{}",
                    enc(&self.owner),
                    enc(&self.name),
                    enc(&default)
                )),
            ),
        ];
        let mut last_err = None;
        for (k, url) in urls {
            if kind != 0 && kind != k {
                continue;
            }
            match self.get_cached(&url, &token).await {
                Ok((value, _)) => {
                    let sha = if k == 1 {
                        value
                            .get("object")
                            .and_then(|o| o.get("sha"))
                            .and_then(as_str)
                            .or_else(|| value.get("sha").and_then(as_str))
                    } else if k == 2 {
                        value
                            .get("commit")
                            .and_then(|c| c.get("sha"))
                            .and_then(as_str)
                            .or_else(|| value.get("sha").and_then(as_str))
                    } else {
                        value.get("sha").and_then(as_str)
                    };
                    if let Some(sha) = sha {
                        if !sha.is_empty() {
                            *self.default_head_kind.lock().unwrap() = k;
                            return Ok(sha.to_string());
                        }
                    }
                    last_err = Some(Error::Invalid("GitHub did not return the default branch head".into()));
                }
                Err(Error::Api { status: 404, .. }) => continue,
                Err(e) => {
                    last_err = Some(e);
                    break;
                }
            }
        }
        Err(last_err.unwrap_or_else(|| Error::Invalid("GitHub did not return the default branch head".into())))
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
        let url = self.api_url(&format!(
            "repos/{}/{}/commits/{}",
            enc(&self.owner),
            enc(&self.name),
            enc(sha)
        ));
        let value = match self.get_cached(&url, &token).await {
            Ok((value, _)) => value,
            Err(_) => return Ok(String::new()),
        };
        let mut fields: Vec<String> = Vec::new();
        if let Some(login) = value
            .get("author")
            .and_then(|a| a.get("login"))
            .and_then(as_str)
        {
            fields.push(login.to_string());
        }
        if let Some(commit_author) = value.get("commit").and_then(|c| c.get("author")) {
            if let Some(name) = commit_author.get("name").and_then(as_str) {
                fields.push(name.to_string());
            }
            if let Some(email) = commit_author.get("email").and_then(as_str) {
                fields.push(email.to_string());
            }
        }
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
