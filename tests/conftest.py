"""Shared session-scoped PostgreSQL instance for fast, isolated tests."""
import psycopg
import pytest


@pytest.fixture(scope="session")
def pg_server(tmp_path_factory):
    pgserver = pytest.importorskip("pgserver")
    with pgserver.get_server(tmp_path_factory.mktemp("pg"), cleanup_mode="delete") as pg:
        yield pg.get_uri()


@pytest.fixture
def pg_uri(pg_server):
    with psycopg.connect(pg_server, autocommit=True) as conn:
        conn.execute("DROP SCHEMA public CASCADE; CREATE SCHEMA public")
    return pg_server
