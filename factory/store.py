"""PostgreSQL owns cross-node exclusion and the disposable GitHub cache."""
from contextlib import contextmanager
from psycopg.types.json import Jsonb

SCHEMA = """
CREATE TABLE IF NOT EXISTS notices(id bigserial PRIMARY KEY, ticket bigint, reference text,
 message text, attempts int DEFAULT 0, due timestamptz DEFAULT now());
CREATE TABLE IF NOT EXISTS deliveries(id text PRIMARY KEY, received timestamptz DEFAULT now());
CREATE TABLE IF NOT EXISTS meta(key text PRIMARY KEY, value jsonb NOT NULL);
CREATE TABLE IF NOT EXISTS inbox(number bigint PRIMARY KEY, data jsonb NOT NULL);
CREATE TABLE IF NOT EXISTS jobs(
 id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, ticket bigint NOT NULL UNIQUE,
 grant_hash text UNIQUE, deadline bigint, task jsonb, source bytea, checkpoint jsonb,
 result jsonb, spent double precision DEFAULT 0, touched bigint, meta jsonb, attempt int DEFAULT 0);
ALTER TABLE jobs ADD COLUMN IF NOT EXISTS heartbeat bigint;
CREATE INDEX IF NOT EXISTS active_tickets ON inbox ((data->>'updated_at'),number)
 WHERE data->>'status' IN ('running','queued','publishing');
CREATE TABLE IF NOT EXISTS logs(seq bigserial PRIMARY KEY, ticket bigint, run bigint,
 at bigint,kind text,body text);
CREATE INDEX IF NOT EXISTS ticket_log ON logs(ticket,seq);
"""


class Store:
    def __init__(self, pool):
        self.pool = pool
        with pool.connection() as c:
            c.execute("SELECT pg_advisory_xact_lock(-3)")
            c.execute(SCHEMA)

    @contextmanager
    def lock(self, key):
        with self.pool.connection() as c:
            if not c.execute("SELECT pg_try_advisory_xact_lock(%s) AS ok", (key,)).fetchone()["ok"]:
                raise BlockingIOError
            yield c

    def get(self, key, default=None):
        with self.pool.connection() as c:
            row = c.execute("SELECT value FROM meta WHERE key=%s", (key,)).fetchone()
            return row["value"] if row else default

    def put(self, c, key, value):
        c.execute("INSERT INTO meta VALUES(%s,%s) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                  (key, Jsonb(value)))

    def ticket(self, c, n):
        row = c.execute("SELECT data FROM inbox WHERE number=%s", (n,)).fetchone()
        return row["data"] if row else {}

    def revision(self):
        with self.pool.connection() as c:
            return tuple((r["key"], r["value"]) for r in c.execute(
                "SELECT key,value FROM meta WHERE key IN ('base','paused','failures','revision','linear_delayed') ORDER BY key"))

    def save(self, c, t):
        changed = c.execute("""INSERT INTO inbox VALUES(%s,%s) ON CONFLICT(number)
                             DO UPDATE SET data=excluded.data WHERE inbox.data IS DISTINCT FROM excluded.data""",
                            (t["number"], Jsonb(t)))
        if changed.rowcount:
            self.put(c, "revision", c.execute("SELECT txid_current() AS id").fetchone()["id"])

    def tickets(self):
        with self.pool.connection() as c:
            return [r["data"] for r in c.execute("SELECT data FROM inbox ORDER BY number DESC")]

    def output(self, n, after):
        with self.pool.connection() as c:
            return c.execute("SELECT seq,run,at,kind,body AS text FROM logs WHERE ticket=%s AND seq>%s "
                             "ORDER BY seq LIMIT 1000", (n, after)).fetchall()

    def dismiss(self, c, numbers, dismissed):
        for n in sorted(numbers):
            if not c.execute("SELECT pg_try_advisory_xact_lock(%s) AS ok", (n,)).fetchone()["ok"]:
                raise BlockingIOError
            t = self.ticket(c, n)
            if t:
                self.save(c, dict(t, dismissed=dismissed))

    def cancel(self, c, n):
        c.execute("DELETE FROM jobs WHERE ticket=%s", (n,))

    def claim(self, c, n, limit, ts):
        if not c.execute("SELECT pg_try_advisory_xact_lock(-2) AS ok").fetchone()["ok"]:
            return
        if c.execute("SELECT count(*) AS n FROM jobs").fetchone()["n"] >= limit:
            return
        return c.execute("INSERT INTO jobs(ticket,touched) VALUES(%s,%s) RETURNING id", (n, ts)).fetchone()["id"]

    def job(self, c, n):
        return c.execute("""SELECT id,attempt,deadline,touched,heartbeat,spent,meta,result,task,source IS NOT NULL AS prepared,
                         checkpoint->'index' AS progress FROM jobs WHERE ticket=%s FOR UPDATE""", (n,)).fetchone()

    def prepare(self, c, n, source, meta, task, deadline):
        c.execute("UPDATE jobs SET source=%s,meta=%s,task=%s,deadline=%s WHERE ticket=%s",
                  (source, Jsonb(meta), Jsonb(task), deadline, n))

    def attempt(self, c, n, digest, ts):
        c.execute("UPDATE jobs SET grant_hash=%s,attempt=attempt+1,heartbeat=%s WHERE ticket=%s", (digest, ts, n))

    def active(self):
        with self.pool.connection() as c:
            return [r["number"] for r in c.execute(
                "SELECT number FROM inbox WHERE data->>'status' IN ('running','queued','publishing') "
                "ORDER BY (data->>'status'='queued'),data->>'updated_at',number LIMIT 32")]

    def prune(self, c, before):
        c.execute("DELETE FROM deliveries WHERE received<now()-interval '1 day'")
        c.execute("DELETE FROM notices WHERE attempts>=6 AND due<now()-interval '7 days'")
        c.execute("DELETE FROM logs WHERE at < %s AND ticket NOT IN (SELECT ticket FROM jobs)", (before,))
        c.execute("DELETE FROM web_audit WHERE ctid IN (SELECT ctid FROM web_audit ORDER BY at DESC OFFSET 10000)")

    def delivered(self, c, delivery):
        return c.execute("INSERT INTO deliveries(id) VALUES(%s) ON CONFLICT DO NOTHING", (delivery,)).rowcount

    def notify(self, c, ticket, reference, message):
        c.execute("INSERT INTO notices(ticket,reference,message) VALUES(%s,%s,%s)", (ticket, reference, message))

    def deliver(self, slack):
        with self.pool.connection() as c:
            event = c.execute("""SELECT * FROM notices WHERE attempts<6 AND due<=now()
                                 ORDER BY id LIMIT 1 FOR UPDATE SKIP LOCKED""").fetchone()
            if not event:
                return
            if slack.send(event):
                c.execute("DELETE FROM notices WHERE id=%s", (event["id"],))
            else:
                c.execute("""UPDATE notices SET attempts=attempts+1,
                             due=now()+interval '10 seconds'*power(2,attempts) WHERE id=%s""", (event["id"],))
                if event["attempts"] == 5:
                    print(f"Slack delivery failed for ticket {event['ticket']}", flush=True)
