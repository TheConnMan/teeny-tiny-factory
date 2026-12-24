# From label to reviewed commit

One installation serves one repository. Both replicas can handle a request or pick up work. PostgreSQL coordinates them so a browser can reconnect to either one. The factory allows one to three concurrent agents. Three is both the default and the ceiling. More web replicas do not raise that limit.

```text
Private browser  -> HTTPS proxy -> web :8080   -> Engine -> Store -> PostgreSQL
Signed providers -> HTTPS proxy -> hooks :8083 ---------> Store
                                    Engine -> GitHub or Linear (tickets)
                                    Engine -> GitHub (Git, PRs, checks)
                                    Engine -> Kubernetes Job -> gate :8081 -> model
                                                                 |-> PostgreSQL
                                    Slack Socket Mode & Block Kit <-> slack_threads / slack_runs
                                    Slack webhook loop <- notices in PostgreSQL
```

## Where to change things

1. [Domain](factory/domain.py) turns provider data into status, permissions and workflow steps. It does no I/O. A declined result waits in Needs You until a maintainer acknowledges it; a follow-up comment can start another run.
2. [Engine](factory/engine.py) decides when to act. Its constructor takes objects with the methods it needs. The tracker reads issues and writes comments, the host checks and merges PRs, the publisher prepares and publishes Git changes, and the cluster manages attempts. [Main](factory/main.py) supplies concrete implementations. GitHub plays both tracker and host by default. Linear replaces only ticket operations for its team.
3. [Web](factory/web.py) checks sessions, roles, origin and request tokens. Admins manage settings and pause, members act on tickets, viewers read. A local login speaks through the app. GitHub sign-in uses the user's token for comments. A shared database holds sessions and audit entries. Each replica caches its own inbox by revision. The browser receives a snapshot, then changes over a server event stream. Reconnection can require another snapshot.
4. [Store](factory/store.py) owns SQL for the engine. Hooks also use Store. Gate and web execute their own SQL. [Boundary checks](deploy/check-boundaries.py) catch imports across layers. They cannot verify adapter behavior. [Engine tests](tests/test_engine.py) substitute the remote providers and cluster while keeping real Git and PostgreSQL.

## A single run

This example shows one possible division of work. Either replica can handle the next step.

```text
GitHub         Replica A            PostgreSQL         Replica B           Job
  |--signed POST-->|                     |                 |                |
  |                |---mark dirty------->|                 |                |
  |<-----202-------|                     |                 |                |
  |<--read issue---|                     |                 |                |
  |                |---queue ticket----->|<--claim slot----|                |
  |                |                     |<--save task-----|                |
  |                |                     |<--save grant----|---launch------>|
  |                |<------------checkpoint and result via gate-------------|
  |                |---save progress---->|                 |                |
  |<---publish-----|                     |                 |                |
  |<---merge-------| after approval of the current head     |                |
```

1. A signed delivery requests a refresh. Either replica checks for work every two seconds. One holds the sync lock. It reads current provider state, so a duplicate delivery cannot directly launch a Job. Periodic reads cover missed events. A first label must come from someone in both the configured allowlist and settings. An addressed comment can queue a follow-up on an existing eligible ticket.
2. Each replica ticks once per second. A transaction lock per ticket excludes competing actions. A separate shared lock serializes capacity checks and job insertion. Losing a database connection rolls back unfinished local changes. A slow remote call can keep that ticket busy. Refresh before retrying a busy action.
3. The [cluster adapter](factory/cluster.py) names Jobs by job ID and attempt. The [worker](factory/worker.py) gets source, task and saved progress through the [gate](factory/gate.py). It has a run grant, no repository key or Kubernetes token. A missing Job can be recreated under the same attempt. A replacement increments the attempt and invalidates the old grant. A step interrupted before its checkpoint can repeat.
4. The [publisher](factory/publish.py) applies the worker result against Git history. It refuses edits under `.github/workflows/` and marks commits to skip CI if automatic CI is off, the PR changes `.github/` or the edit touches recognized CI configuration. A person approves a PR and head SHA. Running checks can defer that specific approval. A changed head, failed checks, conflict or expired approval invalidates it. Inspect the new diff before approving again.

## Failure boundaries

GitHub and Linear retain visible work. The database also holds unpublished source, checkpoints, costs, approvals, settings, sessions and optional Slack notices. A tracker import cannot recover those. A remote write and a SQL commit are separate operations. After an ambiguous failure, compare the branch, PR and comment history before retrying. Slack can deliver twice. See [recovery](DEPLOYMENT.md#recover) before replacing a database.

Two processes on one machine cover a process crash. A host outage also needs independent placement, reachable ingress, a surviving database and a working Kubernetes control plane. The manifest merely prefers separate hosts. The [test guide](TESTING.md) distinguishes repeatable checks from infrastructure drills.
