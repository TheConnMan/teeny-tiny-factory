# Install and operate one factory

Use a dedicated namespace, an empty PostgreSQL 16 database owned by the app role, a registry the nodes can pull from and a Kubernetes network plugin that enforces NetworkPolicy. Use Linux amd64 workers. Keep TLS on the browser and webhook routes. Provide a private, authenticated database connection and a model endpoint compatible with the configured model. The manifest supplies neither ingress nor PostgreSQL.

## Try one ticket

Start with a disposable GitHub repository containing a README. The goal is one small pull request that you can inspect and close. Leave Slack, Linear and webhooks for later.

**Already running a factory?** Skip to [Connect GitHub and run a ticket](#connect-github-and-run-a-ticket).

**Installing from scratch?** You need the infrastructure above, a model key for a tool-calling Chat Completions endpoint, and permission to create a GitHub App. Use a shell with Git, Python 3, Docker, OpenSSL and kubectl. The factory sends repository content to the model, so use a project approved for that endpoint.

1. In a fresh Bash shell at the repository root, create the four required secret files outside the checkout. Paste values at the hidden prompts. Use a URL of the form `postgresql://USER:PASSWORD@HOST/DB?sslmode=require` with a host reachable from the cluster.

```bash
umask 077
SECRET_DIR=$(mktemp -d)
openssl rand -hex 32 > "$SECRET_DIR/worker-secret"
for key in database-url model-key admin-login; do
  read -rsp "Enter $key (admin-login uses username:password): " value
  printf '\n'
  printf '%s' "$value" > "$SECRET_DIR/$key"
  unset value
done
```

2. Run the [build and install commands](#build-and-install) below. Replace the example settings, including your GitHub login in `TF_ALLOWED_LOGINS`. Preserve the worker secret in your secret manager before removing the temporary files. Check that both pods are ready and your private HTTPS address returns `ok` at `/ready`. A disconnected factory can be ready for setup.

### Connect GitHub and run a ticket

1. Sign in with the local administrator login. Open **Admin → Connections → Code**. If GitHub is already configured, check the repository shown below Connections. Otherwise choose **Set up → Create GitHub App**. Install the app only on the trial repository, generate a private key, enter the numeric App ID, select the PEM file, then choose **Test connection** and **Connect**. Use **GitHub Issues** for Tickets.
2. Create the label `teeny-tiny` under **Issues → Labels** in GitHub. Reopen Admin and check **Labels that start work**. Select only `teeny-tiny`. Confirm your GitHub login is under **People**. In **Workflow**, set **Default model** to a model your endpoint serves. Leave each step override blank. Set **Tickets at once** to 1, choose a spending limit and leave automatic repairs and CI off. Save changes.
3. Create a GitHub issue titled **Add a project description**. In the body write “Add the sentence ‘This is a factory trial.’ below the first heading in README.md. Change no other files. Verify the sentence occurs exactly once.” Apply `teeny-tiny` using the allowed GitHub account after the first sync.
4. Watch **Working**, then open the ticket. Without webhooks the next sync normally starts within 90 seconds. Success means one PR with one sentence added and no unrelated changes. Close the PR without merging. If the issue never appears, verify the selected repository, label and login. If work fails, open the failed step and check the model name, spending limit and worker output.

### Build and install

1. From the checkout root set these example values to your own. Use a clean commit and immutable image tags. Build in an authorized build environment. Record both image digests and the configuration revision with the release.

```sh
set -eu
export KUBECTL_CONTEXT=example-context NAMESPACE=factory-team
export TF_REPO=example/project TF_ALLOWED_LOGINS=example-maintainer
export TF_ORIGINS=https://factory.example.org TF_PUBLIC_URL=https://factory.example.org
export TF_MODEL_UPSTREAM=https://model.example.org/v1 TF_IMPORT_EXISTING=true
revision=$(git rev-parse HEAD)
export IMAGE=registry.example.org/team/factory:$revision
export AGENT_IMAGE=registry.example.org/team/agent:$revision
docker build -f deploy/Dockerfile -t "$IMAGE" .
docker build -f deploy/agent/Dockerfile -t "$AGENT_IMAGE" .
docker push "$IMAGE"
docker push "$AGENT_IMAGE"
```

2. Keep the same shell so `SECRET_DIR` still points to your four files. Confirm the target context. The create commands intentionally fail on an existing namespace or Secret. Use the upgrade procedure for an existing installation.

```sh
kubectl --context "$KUBECTL_CONTEXT" create namespace "$NAMESPACE"
factoryctl() {
  kubectl --context "$KUBECTL_CONTEXT" --namespace "$NAMESPACE" "$@"
}
factoryctl create secret generic factory --from-file="${SECRET_DIR:?}/"
deploy/ship.sh
factoryctl get pods -l app=factory -o wide
factoryctl get endpointslices -l kubernetes.io/service-name=factory
```

3. Route the private HTTPS origin to Service `factory` port 8080 via a proxy pod labeled `factory-access=web` in that namespace. Session cookies require HTTPS. Preserve Origin and allow unbuffered event streams. Agents alone reach 8081. The Service must exist before engine Pods start because they use its injected host address. Allow engine access to DNS, Kubernetes API, PostgreSQL, GitHub, the model and any enabled providers. Agent egress goes only to the gate. Do not add a broader policy that grants other access.
4. Check both pods are Ready and on distinct nodes if host availability matters. Verify `curl -fsS "$TF_PUBLIC_URL/ready"` returns `ok`. With GitHub configured, readiness means a sync has succeeded at least once. Check current sync time separately. Sign in, verify repository, models, spend and people in Admin. Import mode suppresses existing GitHub labels on first sync only. New authorized labels can start immediately. On the disposable repo apply the label to one new issue, verify one Job, one outcome and the expected PR head. Confirm viewer access in a second browser. Keep merges manual.
5. For webhooks follow [provider setup](README.md#events-and-integrations). Only forward the signed POST paths to 8083 from a separate same-namespace proxy labeled `factory-access=hooks`. The listener starts only with a signing secret. Verify a provider ping, the next sync and rejection of unsigned requests before relying on events.

Return to [Connect GitHub and run a ticket](#connect-github-and-run-a-ticket).

### Optional preconfigured connections

1. Install a GitHub App on just the target repository. Give it read and write for contents, issues, pull requests and Actions (reruns), plus read for checks and metadata. Keep branch protection in place. Create the `teeny-tiny` label. Check the default branch's `tiny-factory.yaml` and ensure its setup and check commands work in the isolated worker without network downloads. The workflow's optional `image` key does not select the worker. Only `AGENT_IMAGE` does. Test first on a disposable repository.
2. In a protected directory outside the checkout, create one file per [Secret key](README.md#run-it). Include only required files and keys for enabled integrations. For preconfigured GitHub the names are `app.json` (numeric `id` field), `app.pem`, `database-url`, `worker-secret`, `model-key` and `admin-login`. For two-way Slack Socket Mode add `slack-bot-token`, `slack-app-token` and `slack-users.json` alongside `TF_SLACK_CHANNEL`. Generate the worker key once with `openssl rand -hex 32`. Redirect its output to the protected file. Use separate local users for team access. Back up the keys separately. Keep optional integrations disabled until their destinations are approved.

### Browser checks

The standard worker includes Node, Python and pytest. A job cannot download a browser or dependencies during setup. Build a separate image from the exact worker release in a trusted build environment. Install your project's pinned Playwright package, its matching Chromium build and OS dependencies at build time. Use a shared browser path readable by UID 1000. Keep the worker entry point and restore `USER agent`. Test a headless page load under the same network, memory and security policy before rolling it out.

Set `AGENT_IMAGE` to the immutable browser image and rerun `deploy/ship.sh`. This selects the image for all new jobs in this factory. Admin can change the steps but cannot install packages or select another image. Set the check command in `tiny-factory.yaml` to run your offline browser test against a local server. Keep the old worker available for replacement attempts.

## Upgrade and roll back

For a compatible release, keep the worker secret, database and network endpoints stable. Each run records its worker image when claimed. Keep that immutable image pullable until the run finishes, including replacement attempts. Roll the engine normally and check that the same job continues from its last checkpoint. New claims use the image configured on the replica that claims them. Both versions must understand the same task, grant and checkpoint formats during overlap.

For the first upgrade from unpinned workers, a schema or wire format change, or an incompatible rollback, pause new claims, drain active jobs, freeze incoming changes and take a backup. Save the previous source revision, image pair, Secret version and nonsecret environment. Check database changes for backward compatibility. Run `deploy/ship.sh` with the new image pair and repeat the readiness and sign-in checks. After Secret-only changes run `factoryctl rollout restart deployment/factory` and `factoryctl rollout status deployment/factory --timeout=180s`. Resume once both replicas agree.

If a rollout fails, keep work paused. Restore the previous configuration and compatible Secret, then run the previous revision's ship script with **both** previous image references. A Deployment undo alone leaves policy and Secret changes in place. If the old binary cannot read the new schema, keep writers offline and recover separately. Never overwrite a newer database to fix an image failure.

## Recover

Use PostgreSQL service definitions named `factory_source` and `factory_drill` with protected credentials. The drill target must be a newly created empty database isolated from all running engines. Use matching PostgreSQL client tools. Store backups encrypted off host. They include private code, messages and session data. Choose a backup interval based on how much unpublished work you can afford to lose.

```sh
umask 077
archive=$(mktemp)
pg_dump -Fc -f "$archive" 'service=factory_source'
pg_restore --exit-on-error --no-owner --no-acl -d 'service=factory_drill' "$archive"
psql 'service=factory_drill' -X -v ON_ERROR_STOP=1 <<'SQL'
SELECT data->>'status', count(*) FROM inbox GROUP BY 1;
SELECT ticket, attempt, checkpoint->>'index', deadline FROM jobs;
SELECT key, value FROM meta WHERE key IN ('paused','synced','dirty');
SQL
```

Compare with the recorded backup time, expected ticket counts and checkpoint identifiers. Do not start a connected engine for a drill. Retain the backup under the retention policy and retire the isolated copy after verification.

For a real loss, block traffic and stop every writer, including old workers. Fence the old primary so it cannot accept writes. Restore to a fresh target or promote a verified standby using your database provider's procedure. Compare provider-side PR heads, comments, queued approvals, pending notifications and in-flight work with the restored snapshot **before** reconnecting. Pausing alone does not prevent pending merges or notification delivery. Invalidate restored sessions, discard obsolete approvals and reconcile ambiguous jobs with the operator before allowing writes. Point both replicas at the same recovered endpoint and compatible key set, repeat the checks above, then reopen traffic. Record the last retained checkpoint, outage and any missing actions. Without a backup, start with a new database and import mode. Review each ticket before retrying.

## Diagnose

1. No ready endpoints? Inspect `factoryctl describe deployment factory`, Pod events and `factoryctl logs deployment/factory --tail=100` locally. Check database connectivity, GitHub installation scope and API quota. Never share Secret dumps.
2. Stale inbox? Compare `meta.synced` to `meta.dirty` and inspect `meta.failures`. Verify proxy routing and provider delivery responses. Polling still works without hooks.
3. Stalled worker? Check `factoryctl get jobs`, Pod scheduling, gate connectivity and job heartbeat. A missing Job can be recreated. A lost heartbeat allows replacement after three minutes. Stop from the inbox before a manual retry.
