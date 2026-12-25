from contextlib import contextmanager
from psycopg.types.json import Jsonb
def _fail(cond, message, error=ValueError):
    if cond:
        raise error(message)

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
    def lock(self, key):
        with self.pool.connection() as c:
            if not c.execute("SELECT pg_try_advisory_xact_lock(%s) AS ok", (key,)).fetchone()["ok"]:
                raise BlockingIOError
            yield c

    def get(self, key, default=None, c=None):
        if c is None:
            with self.pool.connection() as c:
                return self.get(key, default, c)
        row = c.execute("SELECT value FROM meta WHERE key=%s", (key,)).fetchone()
        return row["value"] if row else default

    def put(self, c, key, value):
        c.execute("INSERT INTO meta VALUES(%s,%s) ON CONFLICT(key) DO UPDATE SET value=excluded.value",
                  (key, Jsonb(value)))

    def ticket(self, c, n):
        row = c.execute("SELECT data FROM inbox WHERE number=%s", (n,)).fetchone()
        return row["data"] if row else {}

    def _members(self, c=None):
        return self.get("github_members", {}, c=c) or {}

    def _save_members(self, c, data):
        self.put(c, "github_members", data)
        self.put(c, "membership_revision", int(self.get("membership_revision", 0, c=c) or 0) + 1)

    def members(self, c=None):
        return [dict(login=k, **v) for k, v in sorted(self._members(c).items())]

    def _member(self, data, login, github_id=None):
        login = (login or "").strip().lower()
        for key, row in data.items():
            if github_id and row.get("github_id") == github_id:
                return key, row
        if login in data:
            return login, data[login]
        return next(((k, r) for k, r in data.items() if login in (r.get("aliases") or [])), (None, None))

    def seed_members(self, allowed, admin=""):
        admin = (admin or "").strip().lower()
        names = {n.strip().lower() for n in allowed if n and n.strip()} | ({admin} if admin else set())
        if not names:
            return
        with self.pool.connection() as c, c.transaction():
            c.execute("SELECT pg_advisory_xact_lock(74129006)")
            if self.get("membership_seeded", False, c=c):
                return
            data = self._members(c)
            for name in sorted(names):
                data.setdefault(name, dict(github_id=None, aliases=[], state="member",
                                           source="admin" if name == admin else "deployment", version=1))
            self._save_members(c, data)
            self.put(c, "membership_seeded", True)

    def member_state(self, c, login, github_id=None, admin=""):
        login = (login or "").strip().lower()
        if not login:
            return None
        if admin and login == admin.strip().lower():
            return "member"
        key, row = self._member(self._members(c), login, github_id)
        if not row:
            return None
        if (github_id and row.get("github_id") not in (None, github_id)) or row.get("state") != "member":
            return "denied"
        return "member" if row.get("github_id") is not None or key == login else "denied"

    def resolve_member(self, c, name, github_id, admin=""):
        login = (name or "").strip().lower()
        if not login:
            return False
        if admin and login == admin.strip().lower():
            return True
        c.execute("SELECT pg_advisory_xact_lock(74129006)")
        data = self._members(c)
        key, row = self._member(data, login, github_id)
        if not row:
            if not github_id or login in data:
                return False
            data[login] = dict(github_id=github_id, aliases=[], state="pending", source="signin", version=1)
            self._save_members(c, data)
            return False
        if (github_id and row.get("github_id") not in (None, github_id)) or row.get("state") == "revoked":
            return False
        if row.get("state") == "pending":
            if github_id and row.get("github_id") == github_id and login != key:
                data[login] = dict(data.pop(key), version=row.get("version", 1) + 1)
                self._save_members(c, data)
            return False
        if row.get("github_id") is None:
            if not github_id:
                return True
            if key != login:
                return False
            row.update(github_id=github_id, version=row.get("version", 1) + 1)
            self._save_members(c, data)
            return True
        if github_id and login != key:
            aliases = [a for a in row.get("aliases") or [] if a != login]
            if key not in aliases:
                aliases.append(key)
            data[login] = dict(data.pop(key), aliases=aliases, version=row.get("version", 1) + 1)
            self._save_members(c, data)
        return True

    def change_member(self, c, cmd, fields, admin=""):
        c.execute("SELECT pg_advisory_xact_lock(74129006)")
        login = (fields.get("login") or "").strip()
        _fail(not login, "Choose a GitHub login.")
        current = int(self.get("membership_revision", 0, c=c) or 0)
        _fail(str(fields.get("membership_revision", fields.get("revision", ""))).strip() != str(current), "Membership changed. Reload Admin before saving.")
        confirm = str(fields.get("confirm", fields.get("confirmed", ""))).strip().lower()
        _fail(confirm not in ("true", "yes", "1", "on", login.lower()), "Confirm this membership change.")
        data = self._members(c)
        key, row = self._member(data, login)
        target_admin = (admin and login.lower() == admin) or (row and (
            row.get("source") == "admin" or key == admin or admin in (row.get("aliases") or [])))
        _fail(target_admin, "The deployment administrator cannot be changed here.")
        if cmd == "grant_member":
            _fail(not row or not row.get("github_id"), "That GitHub account must sign in once to verify its identity before access can be granted.")
            _fail(row.get("state") == "member", "That person is already a member.")
            row.update(state="member", source="grant", version=row.get("version", 1) + 1)
        else:
            _fail(not row or row.get("state") != "member", "That person is not an active member.")
            logins = sorted({key, *(row.get("aliases") or [])})
            row.update(state="revoked", version=row.get("version", 1) + 1)
            if c.execute("SELECT to_regclass('web_sessions') AS t").fetchone()["t"]:
                c.execute("DELETE FROM web_sessions WHERE github IS NOT NULL AND lower(login) = ANY(%s)", (logins,))
            c.execute("""UPDATE inbox SET data = (data - 'approval') || CASE WHEN data->>'status'='merging'
                         THEN '{"status":"waiting_ci"}'::jsonb ELSE '{}'::jsonb END
                         WHERE lower(data->'approval'->>'actor') = ANY(%s)""", (logins,))
        self._save_members(c, data)
        return dict(members=self.members(c),
                    membership_revision=int(self.get("membership_revision", 0, c=c) or 0))

    def revision(self):
        with self.pool.connection() as c:
            return tuple((r["key"], r["value"]) for r in c.execute(
                "SELECT key,value FROM meta WHERE key IN ('base','paused','failures','revision','membership_revision') OR key LIKE 'external_delayed:%' ORDER BY key"))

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
                         checkpoint->'index' AS progress FROM jobs WHERE ticket=%s FOR UPDATE""", (n,)).fetchone()

    def prepare(self, c, n, source, meta, task, deadline):
        c.execute("UPDATE jobs SET source=%s,meta=%s,task=%s,deadline=%s WHERE ticket=%s",
                  (source, Jsonb(meta), Jsonb(task), deadline, n))

    def attempt(self, c, n, digest, ts):
        c.execute("UPDATE jobs SET grant_hash=%s,attempt=attempt+1,heartbeat=NULL,contacted=NULL WHERE ticket=%s", (digest, n))

    def contacts(self, c=None):
        if c is None:
            with self.pool.connection() as c:
                return self.contacts(c)
        return {r["ticket"]: r["contacted"] for r in c.execute("SELECT ticket,contacted FROM jobs")}

    def pending_reviews(self, c):
        return c.execute("""SELECT number FROM inbox
            WHERE data->>'status' IN ('pr_open','waiting_ci','merging')""").fetchall()

    def active(self, c=None):
        sql = ("SELECT number FROM inbox WHERE data->>'status' IN ('running','queued','publishing') "
               "ORDER BY (data->>'status'='queued'),"
               "CASE WHEN data->>'status'='queued' THEN CASE data->>'kind' "
               "WHEN 'conflict' THEN 0 WHEN 'ci' THEN 1 ELSE 2 END END,"
               "data->>'updated_at',number LIMIT 32")
        if c is None:
            with self.pool.connection() as c:
                return [r["number"] for r in c.execute(sql)]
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
