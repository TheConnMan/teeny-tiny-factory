use std::path::PathBuf;
use tf_github::GitHub;

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let state_dir = std::env::var("TF_STATE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()))
                .join(".local/state/tiny-factory")
        });
    let app_json_path = std::env::var("TF_APP_JSON")
        .map(PathBuf::from)
        .unwrap_or_else(|_| state_dir.join("app.json"));
    let key_path = std::env::var("TF_APP_PEM")
        .map(PathBuf::from)
        .unwrap_or_else(|_| state_dir.join("app.pem"));
    let api_base = std::env::var("TF_API_BASE").unwrap_or_else(|_| "https://api.github.com".into());
    let owner = std::env::var("TF_OWNER").unwrap_or_else(|_| "TheConnMan".into());
    let repo = std::env::var("TF_REPO").unwrap_or_else(|_| "tiny-factory-practice".into());
    let label = std::env::var("TF_LABEL").unwrap_or_else(|_| "teeny-tiny".into());
    let app: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(&app_json_path)?)?;
    let app_id = app
        .get("id")
        .or_else(|| app.get("app_id"))
        .and_then(|v| v.as_u64().or_else(|| v.as_str().and_then(|s| s.parse().ok())))
        .ok_or("app.json has no app id")?;
    let pem = std::fs::read_to_string(&key_path)?;
    let gh = GitHub::new(api_base, owner, repo, label, app_id, pem)?;
    let issues = gh.labelled_issues().await?;
    for issue in &issues {
        println!(
            "#{} {} by {} (event {} by {})",
            issue.number, issue.title, issue.author, issue.labeled.id, issue.labeled.actor
        );
    }
    println!("{} labelled issue(s)", issues.len());
    Ok(())
}
