"""Local process loss and real dump/restore, with no cluster or live credentials."""
import multiprocessing
from pathlib import Path
import subprocess
import time

import pgserver
import pytest
from psycopg.rows import dict_row
from psycopg_pool import ConnectionPool

from factory.engine import Engine
from factory.gate import create_gate
from factory.store import Store
from test_engine import Jobs, Repo, system


def interrupted_claim(uri, directory, ready):
    class SuspendedStore(Store):
        def save(self, connection, ticket):
            super().save(connection, ticket)
            assert self.job(connection, 7)
            ready.set()
            time.sleep(30)

    with ConnectionPool(uri, kwargs={"row_factory": dict_row}) as pool:
        repo = Repo(directory)
        Engine(SuspendedStore(pool), repo, repo, None, Jobs(), {"TF_REPO": repo.repo}).tick()


def test_kill_engine_during_claim(system, tmp_path):
    (a, b), _, jobs, pool = system
    a.sync()
    ctx = multiprocessing.get_context("spawn")
    ready = ctx.Event()
    owner = ctx.Process(target=interrupted_claim, args=(pool.conninfo, tmp_path, ready))
    owner.start()
    try:
        assert ready.wait(10), "engine never acquired the ticket"
        with pytest.raises(BlockingIOError), b.store.lock(7):
            pytest.fail("competing engine acquired the same ticket")
        b.tick()
        assert b.state()["tickets"][0]["status"] == "queued"
        assert not jobs.started
    finally:
        owner.kill()
        owner.join(5)
    assert owner.exitcode == -9
    until = time.monotonic() + 5
    while not jobs.started and time.monotonic() < until:
        b.tick()
        time.sleep(0.02)
    assert len(jobs.started) == 1
    assert b.state()["tickets"][0]["run"] == 1
    with pool.connection() as c:
        assert c.execute("SELECT id,attempt FROM jobs").fetchall() == [
            dict(id=key, attempt=1) for key, attempt in jobs.started
        ]


def test_restore_inflight_job(system, tmp_path):
    (a, _), _, jobs, pool = system
    a.sync()
    for _ in range(4):
        a.tick()
    key = next(iter(jobs.started))
    gate = create_gate(pool, {}).test_client()
    checkpoint = dict(index=1, summary="Plan", files={})
    headers = {"Authorization": "Bearer " + jobs.token(*key)}
    assert gate.post("/checkpoint", json=checkpoint, headers=headers).status_code == 200
    source = gate.get("/source", headers=headers)
    assert source.status_code == 200 and source.data
    tools = Path(pgserver.__file__).parent / "pginstall/bin"
    dump = tmp_path / "archive"
    subprocess.run([tools / "pg_dump", "-Fc", "-f", dump, pool.conninfo], timeout=20, check=True)
    a.action("stop", 7, {}, "alex")
    with pgserver.get_server(tmp_path / "restore", cleanup_mode="delete") as target:
        subprocess.run([tools / "pg_restore", "--exit-on-error", "--no-owner", "--no-acl",
                        "-d", target.get_uri(), dump], timeout=20, check=True)
        with ConnectionPool(target.get_uri(), kwargs={"row_factory": dict_row}) as restored:
            store = Store(restored)
            client = create_gate(restored, {}).test_client()
            assert client.get("/source", headers=headers).data == source.data
            assert client.get("/task", headers=headers).json["checkpoint"] == checkpoint
            with restored.connection() as c:
                assert store.ticket(c, 7)["status"] == "running"
                job = store.job(c, 7)
                assert job is not None
                assert (job["id"], job["attempt"]) == key
                assert job["prepared"] and job["progress"] == 1
                assert c.execute("SELECT checkpoint FROM jobs").fetchone()["checkpoint"] == checkpoint
                assert store.claim(c, 8, 3, int(time.time())) > job["id"]


def test_run_ledger_and_totals_survive_restore(system, tmp_path):
    from factory.domain import ticket_costs

    (a, _), _, _, pool = system
    a.sync()
    with a.store.lock(7) as c:
        ticket = a.store.ticket(c, 7)
        ticket.update(run=2, cost_usd=0.03, ledger={
            "1": dict(revision="a" * 40, ci="failed", ci_url="old", ended_at=10, cost_usd=0.19, pending_usd=0.01),
            "2": dict(revision="b" * 40, ci="passed", ci_url="new", ended_at=20, cost_usd=0.03, pending_usd=0),
        })
        a.save(c, ticket)
    tools = Path(pgserver.__file__).parent / "pginstall/bin"
    dump = tmp_path / "ledger.dump"
    subprocess.run([tools / "pg_dump", "-Fc", "-f", dump, pool.conninfo], timeout=20, check=True)
    with pgserver.get_server(tmp_path / "ledger-restore", cleanup_mode="delete") as target:
        subprocess.run([tools / "pg_restore", "--exit-on-error", "--no-owner", "--no-acl",
                        "-d", target.get_uri(), dump], timeout=20, check=True)
        with ConnectionPool(target.get_uri(), kwargs={"row_factory": dict_row}) as restored:
            store = Store(restored)
            with restored.connection() as c:
                ticket = store.ticket(c, 7)
            assert ticket["ledger"]["1"]["cost_usd"] == pytest.approx(0.19)
            assert ticket["ledger"]["1"]["pending_usd"] == pytest.approx(0.01)
            total, pending, incomplete = ticket_costs(ticket)
            assert total == pytest.approx(0.22) and pending == pytest.approx(0.01) and not incomplete
