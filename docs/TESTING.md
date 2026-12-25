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
node --check web/static/app.js && node --check web/static/mode.js
python3 -m pytest -q
```

The [workflow](../.github/workflows/check.yml) runs on pushes and pull requests. Missing Chromium or PostgreSQL tooling should fail the job. Run an individual file with `python3 -m pytest -q tests/test_recovery.py`.

1. [Browser](../tests/test_browser.py) drives real Chromium, two web servers, the engine and PostgreSQL. A desktop login, keyboard navigation, saved theme, follow-up, live phone update, viewer restrictions and sign-out must agree. A mobile merge must reject a changed head and accept a fresh approval. The tracker is simulated. A narrow viewport checks horizontal overflow, not every phone browser or visual detail.
2. [Engine](../tests/test_engine.py) races actions, runs a scripted subprocess through the HTTP gate and uses a local Git repository. It checks that a replaced worker cannot submit a result, that only one competing merge wins and that approvals expire when the reviewed commit changes. [Publication](../tests/test_publish.py) checks preservation of edits. [Gate](../tests/test_gate.py) covers worker requests. [Web](../tests/test_web.py) covers sessions, roles and request validation. [Integrations](../tests/test_integrations.py) use synthetic provider traffic.
3. [Recovery](../tests/test_recovery.py) kills a separate Python process after it writes a claim but before commit. The other engine must wait, then start one attempt within five seconds. A second test dumps an active database, changes the source and restores into another PostgreSQL server. It checks the restored source and checkpoint through the worker gate, plus job identity and the next job ID. These tests use ephemeral databases and simulated Kubernetes Jobs.
4. [Deployment](../tests/test_deploy.py) captures the manifest sent by the actual ship script and checks its service, images, probes and policy. It also checks the optional self-test Dockerfile, pinned dependency inputs and build context. No live resources are changed.
5. [Self-host](../tests/test_self_host.py) starts a disposable candidate factory from the job snapshot without `.git`, drives real Chromium through login, an authorized fixture ticket, visible progress and a local PR, and runs a real child check through the candidate worker. Failure, child-check timeout with a separate-session orphan that clears the run marker, and nested refusal at both the pytest and direct launcher entry points publish no PR. A dedicated Linux child-subreaper supervisor process and cleanup budget reap every descendant without touching unrelated pytest processes, close listeners and database resources and remove the temporary workspace.

## Factory eval suite

[Factory evals](../tests/test_evals.py) are a repeatable offline suite of independent factory decision cases. Each case supplies controlled tracker and pull request inputs to the real Engine, Store, Publisher, Git, gate and scripted worker paths, then scores pass or fail against explicit criteria. Cases cover intake authorization, questions and answers, declined and failed runs, stop, merge approval and invalidation, bounded repair, conflict resolution, publication safety, spend limits and an end-to-end scripted run.

Run it with `python3 -m pytest -q tests/test_evals.py`, or select cases with `-k`, for example `python3 -m pytest -q tests/test_evals.py -k merge`. The suite passes only when every case meets all of its criteria, and a failure reports each expected and observed criterion. It needs no network, provider credentials or paid model calls.

The scripted worker stands in for model decisions. Measuring model quality, latency or cost requires a separate trial with a real provider and a budget.

### Offline trace replay

[Trace replay](../tests/test_replay.py) feeds sanitized multi-chunk `opencode` JSONL streams from [fixtures](../tests/fixtures/replays) through the real worker, gate, engine and publisher without network access. A fixture-driven fake `opencode` executable emits recorded stdout and advances on each invocation, covering quoted earlier JSON, tool and step-stop logs, malformed JSON repair, question and answer, `no_pr`, non-concatenative conflict resolution, internal review revisions and GitHub `CHANGES_REQUESTED` follow-ups.

Run it with `python3 -m pytest -q tests/test_replay.py`. It also runs offline as part of default `pytest`. Fixtures contain only synthetic data and must never include secrets or private repositories.

### Opt-in live model evals

[Live evals](../tests/live_evals.py) define six frozen end-to-end scenarios and run only when all of `TF_LIVE_EVAL=1`, `TF_LIVE_MODEL`, `TF_LIVE_UPSTREAM`, `TF_LIVE_KEY` and a positive numeric `TF_LIVE_MAX_USD` are set. Default `pytest` skips the live suite cleanly. The runner enforces the total USD cap through the gate and local budget checks, scores outcome accuracy, executed check pass, impact classification and spend, and writes sanitized replay traces to `tests/fixtures/replays/live` (override with `TF_LIVE_TRACE_DIR`). Set `TF_LIVE_OPENCODE` to select the real `opencode` executable.

```sh
TF_LIVE_EVAL=1 TF_LIVE_MODEL=provider/model TF_LIVE_UPSTREAM=https://provider.example/v1 \
  TF_LIVE_KEY=... TF_LIVE_MAX_USD=2.50 python3 tests/live_evals.py
```

Paid live calls are never run by pull request CI; run them only with an explicit budget and promote sanitized failures into new offline replay fixtures.

## Infrastructure acceptance drill

Use only a disposable deployment with a dedicated repository and database. Record both image digests, node placement, database topology and UTC start. Use a second client to request authenticated state every second with a bounded timeout. Record status, latency, longest gap and whether reauthentication was required. Keep a second viewer open. Use a ticket with an observable checkpoint and a unique expected edit.

1. After checkpoint one, remove one engine Pod. Confirm the other serves the same session and the Deployment returns to two ready replicas. Record any failed requests.
2. Remove the worker Pod after its next checkpoint. Check the job ID, replacement attempt, retained progress, deadline and cost. Require one final edit and one PR. An interrupted step may repeat.
3. Only on dedicated independent hosts, take one worker node offline. Check placement, remaining endpoints, recovery time and duplicates. Restore capacity before the next exercise.
4. With a database operator and a confirmed backup, record a committed marker, fence the primary and promote the standby. Verify the marker, session and checkpoint through the surviving endpoint. Follow the [recovery guide](DEPLOYMENT.md#recover) if any are missing.
5. Stop if isolation, backup or fencing cannot be confirmed. Record failures even if service recovers. Remove the disposable namespace, database and routes and verify removal. Report each unperformed exercise as unverified.

Passing local CI does not establish a host or database availability guarantee. Set the acceptable outage and data loss before the drill. Repeat on the release you intend to operate.

## Self-host journey

Run one offline command from a clean source snapshot (no `.git` needed):

```sh
python3 -m pytest -q tests/test_self_host.py
```

The optional self-test worker image supplies Python 3.12, the pins in `requirements.txt` and `tests/requirements.txt`, and the matching Playwright Chromium shell and system libraries. The disposable factory uses only loopback ports, synthetic tracker and code-host fixtures, a local Git repository, a disposable PostgreSQL server and scripted worker behavior. It never calls live providers or cluster APIs and never starts a second factory or worker. Child processes get explicit environment allowlists, fresh homes and synthetic run-scoped grants; the journey is bounded below 600 seconds including cleanup.

Run the full authoritative suite with:

```sh
python3 -m pytest -q
```

The existing GitHub Actions Check workflow runs the full suite on Python 3.12, discovers these integration cases and still enforces the size and boundary checks. It is unchanged.

### Manual self-test image acceptance

Build the trusted standard worker first, then derive the optional image with an explicit build argument; no candidate source is baked into it. Run the image as UID 1000 from a clean snapshot without `.git` under 1 CPU, 1 GiB memory, 2 GiB ephemeral storage and the existing network limits. Confirm the default worker image behavior is unchanged.

```sh
docker build -f deploy/agent/Dockerfile -t worker:trusted .
docker build -f deploy/agent/Dockerfile.self-test --build-arg WORKER_IMAGE=worker:trusted -t worker:self-test .
docker run --rm --user 1000:1000 --cpus 1 --memory 1g --tmpfs /tmp:rw,size=2g \
  --network none --entrypoint python3 -v "$PWD:/work:ro" -w /work \
  -e PYTHONDONTWRITEBYTECODE=1 worker:self-test -m pytest -q tests/test_self_host.py
```

Check that all success, failure, timeout and nesting cases pass, the browser runs as UID 1000, and no listener, worker, descendant or temporary workspace remains.
