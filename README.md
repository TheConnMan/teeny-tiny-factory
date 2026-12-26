# Tiny Factory

**Turns a ticket into a tested pull request. You decide what ships. Under 10,000 lines of production code.**

![Animation: a "Stop babysitting" cold open, then the Tiny Factory horizon logo with three outcomes (PR ready, one question, no code needed), a two-agent planner and implementer pipeline taking GitHub issue #40 to PR #42, a Slack one-question thread on #41 answered to PR #44, an honest audit of #38 flagging a browser test as NOT TESTED, and an end card for github.com/curie-eng/tiny-factory.](docs/workflow.gif)

Label a GitHub or Linear issue, or describe a change in Slack. The factory plans the work, edits the code and runs your checks. If it needs a decision, it asks in Slack or the shared inbox.

**[Get started with one ticket](docs/DEPLOYMENT.md#try-one-ticket)**

![GitHub, Linear or Slack starts a run. An isolated worker plans, codes and tests. Review the PR or answer a question to resume.](docs/architecture.svg)

[How it works](docs/ARCHITECTURE.md) · [What we’re building](docs/NORTH_STAR.md) · [How we test it](docs/TESTING.md) · [Custom worker images](docs/WORKERS.md)
