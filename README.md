# Teeny Tiny Factory

Label a GitHub issue to get a pull request, a question or a reason why the work stopped. The shared inbox shows comments and worker progress. Merging requires an explicit decision on a particular commit.

**[Try one ticket](DEPLOYMENT.md#try-one-ticket)** · [Architecture](ARCHITECTURE.md) · [North star](NORTH_STAR.md) · [Tests and failure drills](TESTING.md)

Already have a factory URL? Sign in, open **Admin** using the sliders in the sidebar, and follow [Connect GitHub and run a ticket](DEPLOYMENT.md#connect-github-and-run-a-ticket). You can leave Linear, Slack, webhooks and GitHub sign-in off for the first run.

## Run it

Use Python 3.12, Git, PostgreSQL 16 and Kubernetes with network policy enforcement. Build both images from the root with the Dockerfiles in deploy and deploy/agent. Give the factory its own database and namespace. Two engine replicas serve the web app and coordinate work through PostgreSQL. Each agent runs in a separate Job without a Kubernetes service account token.

Create a Secret named `factory` with these keys.

1. Optional when connecting through Admin. Use `app.json` with the GitHub App id and `app.pem` with its signing key. Install the app on the selected repository with access to issues, pull requests, contents, checks and Actions.
2. `database-url` with the PostgreSQL connection string, `worker-secret` with at least 32 random bytes encoded as text, and `model-key` for the model endpoint. Keep the same worker secret on all replicas.
3. `admin-login` containing one username and password separated by a colon. Optional `team-logins` has one username, role and password per line separated by colons. Roles are admin, member and viewer. Restart the replicas after changes.
4. Optional `github-client-secret` for GitHub sign-in. Set TF_PUBLIC_URL and TF_GITHUB_CLIENT_ID and register the public URL followed by `/auth/github/callback`. Allowed GitHub users sign in as members and can post as themselves. Use a local admin account for settings or set TF_GITHUB_ADMIN to one allowed GitHub login. The sliders button opens Admin at the bottom of the sidebar. Local comments are attributed through the app. Expired GitHub sessions require sign-in again.
5. Optional `webhook-secret` for signed requests at `/hooks/github`. When all enabled trackers have signing secrets, the engine reconciles every five minutes as a fallback. Otherwise it checks every 90 seconds. A cold import reads label histories and pull request checks, so large repositories need GitHub API headroom.

Set KUBECTL_CONTEXT, NAMESPACE, IMAGE, AGENT_IMAGE, TF_REPO, TF_ALLOWED_LOGINS, TF_ORIGINS and TF_MODEL_UPSTREAM for `deploy/ship.sh`. Use an owner/repository pair, comma-separated login and HTTPS origin lists, and an OpenAI-compatible base URL including the API version. Route HTTPS to port 8080 from pods labeled `factory-access=web` in the same namespace. Keep port 8081 private to the workers. Check `/ready` before routing requests.

## Admin connections

Open Admin and choose Connections. Set up GitHub for the configured repository, then choose GitHub Issues or Linear as the ticket source. Pair each Linear or Slack member ID with an allowed GitHub login. Test connection checks access without saving. Connect stores encrypted settings shared by all replicas. Disconnect overrides mounted defaults and leaves ticket history intact. Revoke credentials at the provider separately.

Back up the shared `provider-key` separately from PostgreSQL. Without that optional key the factory uses the shared worker secret for encryption. Keep the same key across upgrades and restores. Changing it without re-encrypting the saved settings prevents startup.

## Workflow models

In Admin, Workflow sets one default model. Each step can override it with a model available at the configured endpoint. Edit, reorder or reset steps here. Admin saves steps to PostgreSQL. Reset restores the repository workflow. Setup, check and timeout stay in tiny-factory.yaml. Running jobs retain their workflow and worker image across compatible rolling upgrades. Use immutable image tags and retain older images until their jobs finish. Changes to the worker protocol require a migration before rollout.

In Connections, choose GitHub or Linear for tickets. Choose one or more start labels per source. Any selected label applied by an approved person can start work, including on existing tickets. Automatic CI and conflict repairs are opt-in and share one attempt per factory PR. The repair gets a fresh run budget and requires the last factory-published revision. Merge still requires approval. Dependabot triage needs alerts read permission. Admin shows up to 20 open alerts by severity with the first patched version when available. It never publishes advisory details to tickets or Slack. A mapped Slack user can reply `retry` to a failed run for a fresh attempt under current limits.

## Events and integrations

The dedicated listener on port 8083 accepts signed POST requests up to 4 MiB. Linear timestamps must be within 60 seconds of server time. Route it from pods labeled `factory-access=hooks`. Keep the UI and worker ports private. For GitHub, register `/hooks/github` on the configured repository with JSON payloads and the same secret. Subscribe to issues, issue comments, pull requests, check runs, workflow runs and pushes. A successful ping returns 202. Verify that `meta.synced` advances past `meta.dirty`. The listener verifies signatures and repository identity, deduplicates identical payloads for a day and requests a fresh read. It never runs instructions from a delivery. Worker coordination still checks PostgreSQL every second.

Linear is optional and adds a single team alongside GitHub issues. Set TF_LINEAR_TEAM to the team key and mount `linear-key` for a dedicated account and `linear-users.json` mapping immutable Linear member UUIDs to allowed GitHub logins. An empty object disables automatic starts from Linear. Add `linear-webhook-secret` and register `/hooks/linear` for issues and comments to enable signed refreshes. Keep the signing key unique to this integration. Restart both replicas after changing secrets.

Existing Linear tickets import without starting work. Apply the configured label as a mapped member for new work. Start follow-up comments with `@factory`. Replies from the inbox use the dedicated Linear account and include the sender's name. Code, PR comments, checks and merges stay on GitHub. The PR includes the Linear identifier and URL. Linear's own GitHub integration controls any automatic issue closure. Use only a team whose issue content is approved for the destination repository.

For Slack, two modes are supported.

1. Two-way Slack Socket Mode for one configured channel (such as `#testing`): set `TF_SLACK_CHANNEL` to the channel name or ID and mount `slack-bot-token` (bot OAuth token), `slack-app-token` (app-level Socket Mode token with `connections:write`) and `slack-users.json` (mapping immutable Slack user IDs to allowed GitHub logins; an empty object disables inbound starts). Grant the Slack app `app_mentions:read`, `channels:history`, `channels:read`, `groups:history`, `groups:read` and `chat:write`, subscribe to `app_mention` and channel/group `message` events, and invite the bot to the configured channel. Mentions from mapped, allowed users create an idempotent GitHub issue and start work. Each run maintains one Block Kit progress message updated in place with `chat.update` on a durable timestamp (inside the mention thread for Slack mentions, or as a channel parent post for GitHub-started runs), showing a compact live step checklist, current activity, questions or outcomes, and ticket, inbox, PR and check links. Edits are coalesced and retried safely across replicas and restarts. Replies in the thread feed the same inbox conversation, and bot or unmapped messages are ignored.
2. One-way webhook notices: mount `slack-webhook` containing an incoming webhook URL bound to the desired channel and set `TF_PUBLIC_URL` to the team inbox origin. Notifications include only a ticket reference, outcome and inbox link. Pending deliveries survive restarts and back off for up to six attempts. A crash after Slack accepts a message can cause a duplicate.

## Recovery

When migrating, stop the old writer before enabling new work. Set TF_IMPORT_EXISTING to true to import preexisting labels without replaying them. Check the inbox before retrying work. The old SQLite store is a separate archive. Sessions, logs and in-flight jobs require a PostgreSQL backup to survive loss of the database. GitHub can reconstruct open labeled tickets and visible results, but cannot reconstruct unpublished work.

Use a durable PostgreSQL endpoint and test backup restoration and primary failover separately. The application manifest does not deploy a database or elect a database primary. A single host, database or ingress can still interrupt service. The worker saves completed steps. Interrupted steps can repeat, so make setup and checks safe to retry. The workflow timeout defaults to 30 minutes and tops out at 24 hours. Heartbeat loss after three minutes triggers replacement, with at most three replacements. The idle limit is 30 minutes. Replacements share the original spending limit and deadline.

The audit table keeps the last 10,000 actions. Finished job logs expire after seven days. Ticket state is shared, but each replica caches its own inbox projection. The first request and reconnections transfer a full snapshot. Normal updates send changed tickets.

## Development

Follow the [test setup](TESTING.md#local-suite) for Python, Chromium and the isolated database. Run `python3 deploy/check-size.py` before adding a dependency or feature. The permanent ceiling is 10,000 physical production lines, including the UI and deployment code.
