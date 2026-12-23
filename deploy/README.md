# Deployment

From the repository root, copy the example to a private directory outside the checkout.

```sh
install -Dm600 deploy/deploy.env.example "$HOME/.config/ttf/deploy.env"
```

Edit the copy and replace the placeholders. The script sources this file as trusted Bash. Run from the repository root with

```sh
TTF_DEPLOY_ENV="$HOME/.config/ttf/deploy.env" ./deploy/apply.sh
```

Without an override the script reads `./deploy.env` from the calling directory. Keep that directory outside the checkout.

Build the release binary first. Use a single-node k3s target with passwordless image import over SSH and the agent image in the selected Docker context. Set the in-cluster API URL, model address and registry allowlist. Put `admin-login`, `app.json`, `app.pem`, `token.sh` and `model-key` in `SOURCE_DIR`. The token helper must work under `WORKER_HOME`. Slack is off unless `ENABLE_SLACK=1` and you provide `slack-token` and `slack-channel`. Preserve `STATE_DIR` for the database password.
