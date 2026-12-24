# Teeny Tiny Factory

Label a ticket, get a pull request.

## Operations

The factory watches one repository. Set TF_REPO to owner/name and TF_ALLOWED_LOGINS to the comma-separated GitHub logins allowed to request work. Set TF_ORIGINS to the private web origin. Mount application credentials, the model key and admin-login in the secrets directory. The first line of admin-login is username:password. Optional team-logins has one username:role:password per line. Roles are admin, member and viewer. Use unique names and long random passwords. Restart after account changes. GitHub sign-in is optional and grants member access. Only GitHub sign-in posts through the person's GitHub account.

The action_log table keeps the last 10,000 authenticated operations, including actor, sign-in source, ticket numbers and outcome. It excludes request bodies. A process killed during an operation may leave no completion record. Three consecutive tracker poll failures turn the status indicator red when state refreshes. Check pod logs for failed audit writes. No external alert transport is configured.

A webhook-secret enables signed POST requests at /hooks/github and stretches polling to at least five minutes. Configure delivery on a trusted route before enabling it. Events coalesce and trigger a fresh GitHub read. A cold import still needs label history, so budget at least one request per uncached ticket plus listing pages, comments and PRs. Keep polling enabled.

## Recovery limits

Only one process owns the database. A standby on the same local volume returns 503 until the operating system releases the writer lock. Route traffic only to ready pods. The shipped manifest starts one copy. SQLite WAL, the gate ledger, sessions and workspaces require the same node. Do not share WAL across network filesystems. A second local copy cannot survive losing the volume or node.

For a binary release on existing images, stage the identical executable under releases/<sha256> on the data volume, verify the digest, mount it read-only at /usr/local/bin/factory and set TF_RELEASE to the digest. Agent jobs mount that same file read-only. Retain the previous executable until all jobs finish. Without TF_RELEASE both images must already contain the right binary.

Use SQLite online backup for factory.db and gate.db or stop writes and copy both with their journal files. Protect the copies as credentials. Restore into an isolated directory, check PRAGMA integrity_check and compare run counts before switching over. Preserve sessions, user tokens, git and runs alongside the databases. An empty cache can reconstruct labeled issues from visible PRs and bot comments. It cannot prove the state of a job that left no GitHub evidence.

Set timeout in tiny-factory.yaml for long work. The overall limit is 24 hours, the idle limit is 30 minutes and at most three replacement jobs may start. A restart reuses the run's original deadline and spending grant. Completed workflow steps survive. An interrupted step may repeat, so setup and checks must tolerate retries.
