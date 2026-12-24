# North star

**A different view into GitHub, plus agent telemetry.** Label a ticket and get a pull request, one question, or a plain reason why not. A team shares one calm screen of agent work, and over time less and less of it needs them.

The number to watch is decisions a person makes per merged pull request. If it isn't falling, we are building toil.

## What ships today

An authorized label can start a run. A person must approve the exact commit to merge. GitHub hosts the code. Teams can also use Linear for tickets and Slack to start runs, follow progress and answer questions. The permanent size limit applies now. The autonomy ladder and lossless recovery below are goals.

Count a decision when someone answers a blocking question, chooses a retry or decides a review. For a consistent comparison, follow each week's merged PRs back to their tickets, count those decisions once across both interfaces and divide by merged PRs. Report stopped and declined tickets alongside that ratio so dropping difficult work cannot look like progress. This is a manual measure today.

## What we own and what we don't

The tracker and code host are the record of published work.

1. The tracker and code host own tickets, comments, questions, answers, pull requests, code, reviews, CI results, labels, assignees and epics.
2. We own metadata and telemetry: which worker holds which ticket, run progress, live logs, cost, settings, logins, and the record of how often the agents were right.
3. Our copy of published work is a cache. We aim to reconstruct it without duplicate work. Today a fresh import can recover visible tickets and PRs. Unpublished changes and checkpoints require a [database backup](DEPLOYMENT.md#recover).

Every pane shows something from GitHub or shows what an agent did. A pane that does neither gets cut.

1. Chat is the ticket's and pull request's comments, both ways. Only an agent's finished replies become comments; its live output stays on our screen.
2. Tests is the CI results and logs.
3. Changes, Merge and Close are the pull request.
4. To request another run on GitHub, an allowed person starts a comment with the app's @mention.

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

Today a person authorizes work with a label, an addressed comment or an inbox action. The factory cannot select its own tickets or approve its own merges. It can wait for checks after someone clicks Merge.

## Design commitments

1. Hexagonal. The domain imports no framework and does no IO. Tickets and code hosting are separate ports, and every port to the outside has a fake, so a new integration is one new adapter.
2. We aim to preserve every edit. Updates, conflict fixes and merges keep both sides' changes, tests included.
3. We aim to survive node loss without repeating work. Today replicas share PostgreSQL and an interrupted step can repeat. See [failure boundaries](ARCHITECTURE.md#failure-boundaries).
4. Runs can last up to 24 hours and resume from completed checkpoints within the original deadline.
5. Every action belongs to a real person or to an agent run.
6. The entire product fits in 10,000 physical production source lines, including the frontend, comments and blank lines. This ceiling is permanent. Tests, CI, documentation, fonts, dependency lists and development checks are separate. Run `python3 deploy/check-size.py` to check the budget. Each new dependency, service, table or pane has to earn its place, and we delete as readily as we add.

## One GitHub App for independent installations

Today each self-hosted factory uses a dedicated GitHub App. Our goal is for an operator to install one public Tiny Factory app, choose repositories and link a server without copying private keys. A shared service would hold the signing key, verify ownership, issue short-lived access scoped to each installation and route signed events to the right server. Before offering this, prove that two independent installations cannot read or act on each other's repositories and that revoking either one leaves the other running.
