# Teeny Tiny Factory

**Turn a ticket into a tested pull request. You decide what ships.**

Label a GitHub or Linear issue, or describe a change in Slack. The factory plans the work, edits the code and runs your checks. If it needs a decision, it asks. Follow along in Slack or the shared inbox, then review the diff on GitHub.

**[Get started with one ticket](DEPLOYMENT.md#try-one-ticket)**

```mermaid
flowchart LR
    A[GitHub Issues or Linear] --> F[Teeny Tiny Factory]
    S[Slack] <--> F
    F --> W[Isolated worker]
    W -->|Changes and test results| F
    F --> P[GitHub pull request]
```

The whole factory fits in 10,000 lines of production code, including the inbox and deployment.

[How it works](ARCHITECTURE.md) · [What we’re building](NORTH_STAR.md) · [How we test it](TESTING.md)
