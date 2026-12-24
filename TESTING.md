# What the checks prove

## Local suite

Use Linux, Python 3.12, Git, Node and Chromium's system libraries. Run from the root as an unprivileged user. These tests need no provider credentials, external database or Kubernetes context. On a fresh CI runner use the workflow's `--with-deps` option to install browser libraries.

```sh
python3 -m venv .venv
. .venv/bin/activate
python3 -m pip install -r requirements.txt -r tests/requirements.txt
python3 -m playwright install chromium --only-shell
python3 deploy/check-size.py
python3 deploy/check-boundaries.py
node --check crates/web/static/app.js && node --check crates/web/static/mode.js
python3 -m pytest -q
```

The [workflow](.github/workflows/check.yml) runs on pushes and pull requests. Missing Chromium or PostgreSQL tooling should fail the job. Run an individual file with `python3 -m pytest -q tests/test_recovery.py`.

1. [Browser](tests/test_browser.py) drives real Chromium, two web servers, the engine and PostgreSQL. A desktop login, keyboard navigation, saved theme, follow-up, live phone update, viewer restrictions and sign-out must agree. A mobile merge must reject a changed head and accept a fresh approval. The tracker is simulated. A narrow viewport checks horizontal overflow, not every phone browser or visual detail.
2. [Engine](tests/test_engine.py) races actions, runs a scripted subprocess through the HTTP gate and uses a local Git repository. It checks that a replaced worker cannot submit a result, that only one competing merge wins and that approvals expire when the reviewed commit changes. [Publication](tests/test_publish.py) checks preservation of edits. [Gate](tests/test_gate.py) covers worker requests. [Web](tests/test_web.py) covers sessions, roles and request validation. [Integrations](tests/test_integrations.py) use synthetic provider traffic.
3. [Recovery](tests/test_recovery.py) kills a separate Python process after it writes a claim but before commit. The other engine must wait, then start one attempt within five seconds. A second test dumps an active database, changes the source and restores into another PostgreSQL server. It checks the restored source and checkpoint through the worker gate, plus job identity and the next job ID. These tests use ephemeral databases and simulated Kubernetes Jobs.
4. [Deployment](tests/test_deploy.py) captures the manifest sent by the actual ship script and checks its service, images, probes and policy. No live resources are changed.

## Factory eval suite

[Factory evals](tests/test_evals.py) are a repeatable offline suite of independent factory decision cases. Each case supplies controlled tracker and pull request inputs to the real Engine, Store, Publisher, Git, gate and scripted worker paths, then scores pass or fail against explicit criteria. Cases cover intake authorization, questions and answers, declined and failed runs, stop, merge approval and invalidation, bounded repair, conflict resolution, publication safety, spend limits and an end-to-end scripted run.

Run it with `python3 -m pytest -q tests/test_evals.py`, or select cases with `-k`, for example `python3 -m pytest -q tests/test_evals.py -k merge`. The suite passes only when every case meets all of its criteria, and a failure reports each expected and observed criterion. It needs no network, provider credentials or paid model calls.

The scripted worker stands in for model decisions. Measuring model quality, latency or cost requires a separate trial with a real provider and a budget.

## Infrastructure acceptance drill

Use only a disposable deployment with a dedicated repository and database. Record both image digests, node placement, database topology and UTC start. Use a second client to request authenticated state every second with a bounded timeout. Record status, latency, longest gap and whether reauthentication was required. Keep a second viewer open. Use a ticket with an observable checkpoint and a unique expected edit.

1. After checkpoint one, remove one engine Pod. Confirm the other serves the same session and the Deployment returns to two ready replicas. Record any failed requests.
2. Remove the worker Pod after its next checkpoint. Check the job ID, replacement attempt, retained progress, deadline and cost. Require one final edit and one PR. An interrupted step may repeat.
3. Only on dedicated independent hosts, take one worker node offline. Check placement, remaining endpoints, recovery time and duplicates. Restore capacity before the next exercise.
4. With a database operator and a confirmed backup, record a committed marker, fence the primary and promote the standby. Verify the marker, session and checkpoint through the surviving endpoint. Follow the [recovery guide](DEPLOYMENT.md#recover) if any are missing.
5. Stop if isolation, backup or fencing cannot be confirmed. Record failures even if service recovers. Remove the disposable namespace, database and routes and verify removal. Report each unperformed exercise as unverified.

Passing local CI does not establish a host or database availability guarantee. Set the acceptable outage and data loss before the drill. Repeat on the release you intend to operate.
