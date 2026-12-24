# North star

**A different view into GitHub, plus agent telemetry.** Label a ticket and get a pull request, one question, or a plain reason why not. A team shares one calm screen of agent work, and over time less and less of it needs them.

The number to watch is decisions a person makes per merged pull request. If it isn't falling, we are building toil.

## What we own and what we don't

GitHub is the backing store. It could equally be Linear, Bitbucket or another tracker or code host.

1. The tracker and code host own tickets, comments, questions, answers, pull requests, code, reviews, CI results, labels, assignees and epics.
2. We own metadata and telemetry: which worker holds which ticket, run progress, live logs, cost, settings, logins, and the record of how often the agents were right.
3. Any copy we keep of the first list is a cache. Wipe our database and the inbox must come back from GitHub, with no duplicate pull request and no repeated work.

Every pane shows something from GitHub or shows what an agent did. A pane that does neither gets cut.

1. Chat is the ticket's and pull request's comments, both ways. Only an agent's finished replies become comments; its live output stays on our screen.
2. Tests is the CI results and logs.
3. Changes, Merge and Close are the pull request.
4. An agent acts on a GitHub comment only when it is addressed.

People can answer from GitHub or from our screen and get the same result.

## How work earns the right to skip the inbox

Work goes ahead without a person in this order, soonest first:

1. Dependency updates: small version bumps, once the release is a few days old.
2. CI failures: the fix can't touch the tests or the CI setup.
3. Bugs: a test fails before the fix and passes after it. If the bug can't be reproduced, ask.
4. Improvements with no architecture change, once someone has approved the ticket.
5. Tickets in an epic a person has planned.

The first three have proof outside the agent. For the last two a person has already said yes, so the yes moves to the front.

Each kind of work earns this from its record: we note whether we would have merged, a person decides as usual, and enough agreement in a row lets it through. One revert puts it back. Passing CI is never enough by itself. The factory starts work on its own only in kinds already trusted to merge.

Auto-merge and starting work on its own are where this is going. Neither is built yet, and until then nothing merges without a person's click.

## How it is built

1. Hexagonal. The domain imports no framework and does no IO. Tickets and code hosting are separate ports, and every port to the outside has a fake, so a new integration is one new adapter.
2. It never loses work. Updates, conflict fixes and merges keep both sides' changes, tests included.
3. It runs on several nodes. Losing a copy of the service, an agent or a node loses no ticket and repeats nothing.
4. Runs can last many hours and resume where they stopped.
5. Every action belongs to a real person or to an agent run.
6. The entire product fits in 10,000 physical production source lines, including the frontend, comments and blank lines. This ceiling is permanent. Tests and development tools are separate. Run `python3 deploy/check-size.py` to check the budget. Each new dependency, service, table or pane has to earn its place, and we delete as readily as we add.
