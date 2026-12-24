# Teeny Tiny Factory

Label a GitHub issue to get a pull request, a question or a reason why the work stopped. The shared inbox shows comments and worker progress. Merging requires an explicit decision on a particular commit.

## Run it

Use Python 3.12, Git, PostgreSQL 16 and Kubernetes with network policy enforcement. Build both images from the root with the Dockerfiles in deploy and deploy/agent. Give the factory its own database and namespace. Two engine replicas serve the web app and coordinate work through PostgreSQL. Each agent runs in a separate Job without a Kubernetes service account token.

Create a Secret named `factory` with these keys.

1. `app.json` with the GitHub App id and `app.pem` with its signing key. Install the app on the selected repository with access to issues, pull requests, contents, checks and Actions.
2. `database-url` with the PostgreSQL connection string, `worker-secret` with at least 32 random bytes encoded as text, and `model-key` for the model endpoint. Keep the same worker secret on all replicas.
3. `admin-login` containing one username and password separated by a colon. Optional `team-logins` has one username, role and password per line separated by colons. Roles are admin, member and viewer. Restart the replicas after changes.
4. Optional `github-client-secret` for GitHub sign-in. Set TF_PUBLIC_URL and TF_GITHUB_CLIENT_ID and register the public URL followed by `/auth/github/callback`. Signed-in GitHub members can post as themselves. Local comments are attributed through the app. Expired GitHub sessions require sign-in again.
5. Optional `webhook-secret` for signed requests at `/hooks/github`. With a webhook the engine reconciles at least every five minutes, otherwise every 90 seconds. A cold import reads label histories and pull request checks, so large repositories need GitHub API headroom.

Set KUBECTL_CONTEXT, NAMESPACE, IMAGE, AGENT_IMAGE, TF_REPO, TF_ALLOWED_LOGINS, TF_ORIGINS and TF_MODEL_UPSTREAM for `deploy/ship.sh`. Use an owner/repository pair, comma-separated login and HTTPS origin lists, and an OpenAI-compatible base URL including the API version. Route HTTPS to port 8080 from pods labeled `factory-access=web` in the same namespace. Keep port 8081 private to the workers. Check `/ready` before routing requests.

## Recovery

When migrating, stop the old writer before enabling new work. Set TF_IMPORT_EXISTING to true to import preexisting labels without replaying them. Check the inbox before retrying work. The old SQLite store is a separate archive. Sessions, logs and in-flight jobs require a PostgreSQL backup to survive loss of the database. GitHub can reconstruct open labeled tickets and visible results, but cannot reconstruct unpublished work.

Use a durable PostgreSQL endpoint and test backup restoration and primary failover separately. The application manifest does not deploy a database or elect a database primary. A single host, database or ingress can still interrupt service. The worker saves completed steps. Interrupted steps can repeat, so make setup and checks safe to retry. The workflow timeout defaults to 30 minutes and tops out at 24 hours. Heartbeat loss after three minutes triggers replacement, with at most three replacements. The idle limit is 30 minutes. Replacements share the original spending limit and deadline.

The audit table keeps the last 10,000 actions. Finished job logs expire after seven days. Ticket state is shared, but each replica caches its own inbox projection. The first request and reconnections transfer a full snapshot. Normal updates send changed tickets.

## Development

Install requirements.txt plus pytest and pgserver. Run `python3 -m pytest -q`, `python3 deploy/check-boundaries.py` and `python3 deploy/check-size.py`. The permanent ceiling is 10,000 physical production lines, including the UI and deployment code.
