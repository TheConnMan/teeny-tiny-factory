"""PostgreSQL owns cross-node exclusion and the disposable GitHub cache."""
from contextlib import contextmanager, nullcontext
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
ALTER TABLE jobs ADD COLUMN IF NOT EXISTS contacted bigint;
ALTER TABLE jobs ADD COLUMN IF NOT EXISTS reserved double precision DEFAULT 0;
ALTER TABLE jobs ADD COLUMN IF NOT EXISTS model_route bytea;
CREATE INDEX IF NOT EXISTS active_tickets ON inbox ((data->>'updated_at'),number)
 WHERE data->>'status' IN ('running','queued','publishing');
CREATE TABLE IF NOT EXISTS logs(seq bigserial PRIMARY KEY, ticket bigint, run bigint,
 at bigint,kind text,body text);
CREATE INDEX IF NOT EXISTS ticket_log ON logs(ticket,seq);
CREATE TABLE IF NOT EXISTS slack_threads(
 channel text NOT NULL, thread_ts text NOT NULL, ticket bigint NOT NULL UNIQUE,
 PRIMARY KEY(channel, thread_ts));
CREATE TABLE IF NOT EXISTS slack_runs(
 ticket bigint NOT NULL, run int NOT NULL, channel text NOT NULL, thread_ts text,
 message_ts text, payload jsonb NOT NULL, digest text NOT NULL, sent_digest text DEFAULT '',
 attempts int DEFAULT 0, due timestamptz DEFAULT now(), sent_at timestamptz,
 PRIMARY KEY(ticket, run));
CREATE TABLE IF NOT EXISTS decision_events(id bigserial PRIMARY KEY, at bigint NOT NULL,
 event_key text UNIQUE NOT NULL, ticket bigint, interface text, actor text, kind text NOT NULL,
 data jsonb NOT NULL DEFAULT '{}'::jsonb);
CREATE TABLE IF NOT EXISTS eval_cases(id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, data jsonb NOT NULL);
CREATE TABLE IF NOT EXISTS eval_suites(id bigint GENERATED ALWAYS AS IDENTITY PRIMARY KEY, data jsonb NOT NULL);
CREATE SEQUENCE IF NOT EXISTS eval_ticket_seq START 1000000000000000;
"""


class Store:
    def __init__(self, pool):
        self.pool = pool
        with pool.connection() as c:
            c.execute("SELECT pg_advisory_xact_lock(-3)")
            c.execute(SCHEMA)
            c.execute("""UPDATE inbox SET data = (data - 'linear_id') || jsonb_build_object(
                'external_id', data->'linear_id', 'external_source', to_jsonb('linear'::text))
                WHERE data ? 'linear_id' AND NOT (data ? 'external_id')""")
            for old, new in (("linear_synced", "external_synced:linear"), ("linear_delayed", "external_delayed:linear")):
                c.execute("INSERT INTO meta SELECT %s, value FROM meta WHERE key=%s ON CONFLICT(key) DO NOTHING", (new, old))
                c.execute("DELETE FROM meta WHERE key=%s", (old,))

    @contextmanager
    def _conn(self, c=None):
        with (self.pool.connection() if c is None else nullcontext(c)) as conn:
            yield conn

    @contextmanager
    def lock(self, key):
        with self.pool.connection() as c:
            if not c.execute("SELECT pg_try_advisory_xact_lock(%s) AS ok", (key,)).fetchone()["ok"]:
                raise BlockingIOError
            yield c

    def get(self, key, default=None, c=None):
        with self._conn(c) as c:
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
                "SELECT key,value FROM meta WHERE key IN ('base','paused','failures','revision') OR key LIKE 'external_delayed:%' ORDER BY key"))

    def _bump_revision(self, c):
        self.put(c, "revision", c.execute("SELECT txid_current() AS id").fetchone()["id"])

    def save(self, c, t):
        changed = c.execute("""INSERT INTO inbox VALUES(%s,%s) ON CONFLICT(number)
                             DO UPDATE SET data=excluded.data WHERE inbox.data IS DISTINCT FROM excluded.data""",
                            (t["number"], Jsonb(t)))
        if changed.rowcount:
            self._bump_revision(c)

    def tickets(self):
        with self.pool.connection() as c:
            return [r["data"] for r in c.execute("SELECT data FROM inbox ORDER BY number DESC")]

    def output(self, n, after):
        with self.pool.connection() as c:
            return c.execute("""
                WITH runs AS (
                  SELECT run FROM logs WHERE ticket=%(n)s GROUP BY run
                  UNION SELECT id FROM jobs WHERE ticket=%(n)s
                ), ordinals AS (
                  SELECT run, (data->>'run')::bigint + 1 - row_number() OVER (ORDER BY run DESC) AS ordinal
                  FROM runs JOIN inbox ON number=%(n)s
                )
                SELECT seq,ordinal AS run,at,kind,body AS text FROM logs JOIN ordinals USING(run)
                WHERE ticket=%(n)s AND seq>%(after)s ORDER BY seq LIMIT 1000
            """, dict(n=n, after=after)).fetchall()

    def dismiss(self, c, numbers, dismissed):
        for n in sorted(numbers):
            if not c.execute("SELECT pg_try_advisory_xact_lock(%s) AS ok", (n,)).fetchone()["ok"]:
                raise BlockingIOError
            t = self.ticket(c, n)
            if t:
                self.save(c, dict(t, dismissed=dismissed))

    def cancel(self, c, n):
        c.execute("DELETE FROM jobs WHERE ticket=%s", (n,))

    def model_lock(self, c):
        c.execute("SELECT pg_advisory_xact_lock(-5)")

    def claim(self, c, n, limit, ts):
        self.model_lock(c)
        if not c.execute("SELECT pg_try_advisory_xact_lock(-2) AS ok").fetchone()["ok"]:
            return
        if c.execute("SELECT count(*) AS n FROM jobs").fetchone()["n"] >= limit:
            return
        job = c.execute("INSERT INTO jobs(ticket,touched) VALUES(%s,%s) RETURNING id", (n, ts)).fetchone()["id"]
        c.execute("INSERT INTO logs(ticket,run,at,kind,body) VALUES(%s,%s,%s,'run','Preparing repository')", (n,job,ts))
        return job

    def job(self, c, n):
        return c.execute("""SELECT id,attempt,deadline,touched,heartbeat,contacted,spent,reserved,meta,result,task,source IS NOT NULL AS prepared,
                         checkpoint->'index' AS progress, checkpoint FROM jobs WHERE ticket=%s FOR UPDATE""", (n,)).fetchone()

    def prepare(self, c, n, source, meta, task, deadline):
        checkpoint = task.get("checkpoint")
        c.execute("UPDATE jobs SET source=%s,meta=%s,task=%s,deadline=%s,checkpoint=%s WHERE ticket=%s",
                  (source, Jsonb(meta), Jsonb(task), deadline,
                   Jsonb(checkpoint) if checkpoint is not None else None, n))

    def attempt(self, c, n, digest, ts):
        c.execute("UPDATE jobs SET grant_hash=%s,attempt=attempt+1,heartbeat=NULL,contacted=NULL WHERE ticket=%s", (digest, n))

    def contacts(self, c=None):
        with self._conn(c) as c:
            return {r["ticket"]: r["contacted"] for r in c.execute("SELECT ticket,contacted FROM jobs")}

    def pending_reviews(self, c):
        return c.execute("""SELECT number FROM inbox
            WHERE data->>'status' IN ('pr_open','waiting_ci','merging')""").fetchall()

    def eval_cases(self):
        with self.pool.connection() as c:
            return [dict(r["data"], id=r["id"]) for r in c.execute("SELECT id,data FROM eval_cases ORDER BY id")]
    def eval_case(self, c, item_id): return self._eval_get(c, "eval_cases", item_id)
    def save_eval_case(self, c, data, item_id=None): return self._eval_save(c, "eval_cases", data, item_id)
    def eval_suite(self, c, item_id): return self._eval_get(c, "eval_suites", item_id)
    def save_eval_suite(self, c, data, item_id=None): return self._eval_save(c, "eval_suites", data, item_id)
    def eval_number(self, c): return c.execute("SELECT nextval('eval_ticket_seq') AS n").fetchone()["n"]

    def _eval_get(self, c, table, item_id):
        row = c.execute(f"SELECT id,data FROM {table} WHERE id=%s", (item_id,)).fetchone()
        return dict(row["data"], id=row["id"]) if row else None

    def _eval_save(self, c, table, data, item_id=None):
        if item_id is None:
            return c.execute(f"INSERT INTO {table}(data) VALUES(%s) RETURNING id", (Jsonb(data),)).fetchone()["id"]
        saved = c.execute(f"UPDATE {table} SET data=%s WHERE id=%s RETURNING id", (Jsonb(data), item_id)).fetchone()
        return item_id if saved else None

    def active(self, c=None):
        sql = ("SELECT number FROM inbox WHERE data->>'status' IN ('running','queued','publishing') "
               "ORDER BY (data->>'status'='queued'),"
               "CASE WHEN data->>'status'='queued' THEN CASE data->>'kind' "
               "WHEN 'conflict' THEN 0 WHEN 'ci' THEN 1 WHEN 'eval' THEN 3 ELSE 2 END END,"
               "data->>'updated_at',number LIMIT 32")
        with self._conn(c) as c:
            return [r["number"] for r in c.execute(sql)]

    def prune(self, c, before):
        c.execute("DELETE FROM deliveries WHERE received<now()-interval '1 day'")
        c.execute("DELETE FROM notices WHERE attempts>=6 AND due<now()-interval '7 days'")
        c.execute("DELETE FROM logs WHERE at < %s AND ticket NOT IN (SELECT ticket FROM jobs)", (before,))
        c.execute("DELETE FROM web_audit WHERE ctid IN (SELECT ctid FROM web_audit ORDER BY at DESC OFFSET 10000)")

    def delivered(self, c, delivery):
        return c.execute("INSERT INTO deliveries(id) VALUES(%s) ON CONFLICT DO NOTHING", (delivery,)).rowcount

    def was_delivered(self, c, delivery):
        return bool(c.execute("SELECT 1 FROM deliveries WHERE id=%s", (delivery,)).fetchone())

    def slack_ticket(self, channel, thread_ts):
        if not channel or not thread_ts:
            return None
        with self.pool.connection() as c:
            row = c.execute("SELECT ticket FROM slack_threads WHERE channel=%s AND thread_ts=%s",
                            (channel, thread_ts)).fetchone()
            return row["ticket"] if row else None

    def slack_thread(self, c, ticket):
        row = c.execute("SELECT channel, thread_ts FROM slack_threads WHERE ticket=%s", (ticket,)).fetchone()
        return (row["channel"], row["thread_ts"]) if row else ("", None)

    def bind_slack_thread(self, c, channel, thread_ts, ticket):
        c.execute("""INSERT INTO slack_threads(channel, thread_ts, ticket) VALUES(%s,%s,%s)
                     ON CONFLICT DO NOTHING""", (channel, thread_ts, ticket))

    def activity(self, c, ticket):
        row = c.execute("""SELECT body FROM logs WHERE ticket=%s ORDER BY seq DESC LIMIT 1""", (ticket,)).fetchone()
        if row and (row["body"] or "").strip():
            return row["body"].strip().splitlines()[-1][:260]
        job = c.execute("SELECT checkpoint->>'summary' AS summary, source IS NOT NULL AS prepared FROM jobs WHERE ticket=%s",
                        (ticket,)).fetchone()
        if not job:
            return ""
        if job["summary"]:
            return job["summary"].strip().splitlines()[-1][:260]
        return "Preparing repository" if not job["prepared"] else ""

    def upsert_slack_run(self, c, ticket, run, channel, thread_ts, payload, digest, urgent=False, coalesce=2):
        c.execute("""INSERT INTO slack_runs(ticket, run, channel, thread_ts, payload, digest, due)
                     VALUES(%s,%s,%s,%s,%s,%s,now())
                     ON CONFLICT(ticket, run) DO UPDATE SET
                       channel=CASE WHEN slack_runs.channel='' THEN excluded.channel ELSE slack_runs.channel END,
                       thread_ts=COALESCE(slack_runs.thread_ts, excluded.thread_ts),
                       payload=excluded.payload,
                       digest=excluded.digest,
                       attempts=0,
                       due=CASE WHEN %s THEN now()
                                WHEN slack_runs.sent_digest <> slack_runs.digest AND slack_runs.due <= now()
                                  THEN slack_runs.due
                                ELSE GREATEST(now(), COALESCE(slack_runs.sent_at, to_timestamp(0))
                                              + make_interval(secs => %s)) END
                     WHERE slack_runs.digest IS DISTINCT FROM excluded.digest""",
                  (ticket, run, channel, thread_ts, Jsonb(payload), digest, urgent, coalesce))

    def deliver_slack(self, slack):
        with self.pool.connection() as c:
            row = c.execute("""SELECT * FROM slack_runs
                               WHERE sent_digest <> digest AND attempts < 6 AND due <= now()
                               ORDER BY due, ticket, run LIMIT 1 FOR UPDATE SKIP LOCKED""").fetchone()
            if not row:
                return False
            try:
                channel_id, message_ts = slack.send_run(row)
            except Exception as exc:
                delay = getattr(exc, "retry_after", None) or (10 * (2 ** row["attempts"]))
                c.execute("""UPDATE slack_runs SET attempts=attempts+1,
                             due=now()+make_interval(secs => %s) WHERE ticket=%s AND run=%s""",
                          (delay, row["ticket"], row["run"]))
                if row["attempts"] == 5:
                    print(f"Slack run update failed for ticket {row['ticket']}", flush=True)
                return False
            c.execute("""UPDATE slack_runs SET channel=%s, thread_ts=COALESCE(thread_ts, %s),
                         message_ts=%s, sent_digest=%s, attempts=0, sent_at=now()
                         WHERE ticket=%s AND run=%s""",
                      (channel_id, message_ts, message_ts, row["digest"], row["ticket"], row["run"]))
            if not row["thread_ts"]:
                self.bind_slack_thread(c, channel_id, message_ts, row["ticket"])
            return True

    def notify(self, c, ticket, reference, message):
        c.execute("INSERT INTO notices(ticket,reference,message) VALUES(%s,%s,%s)", (ticket, reference, message))

    def record_decision(self, c, kind, event_key, ticket=None, interface="", actor="", data=None, at=None):
        changed = c.execute("INSERT INTO decision_events(at,event_key,ticket,interface,actor,kind,data) VALUES"
                            "(COALESCE(%s,extract(epoch from now())::bigint),%s,%s,%s,%s,%s,%s) ON CONFLICT(event_key) DO NOTHING",
                            (at, event_key, ticket, interface, actor, kind, Jsonb(data or {})))
        if changed.rowcount: self._bump_revision(c)
        return bool(changed.rowcount)

    def decisions(self):
        with self.pool.connection() as c:
            return [dict(r) for r in c.execute("SELECT * FROM decision_events ORDER BY id")]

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
