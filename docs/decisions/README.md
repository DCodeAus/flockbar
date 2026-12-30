# Decision records

These are short notes on the big choices behind Flockbar: what we decided,
why, and what it costs us. They're here so a new contributor (or the same
maintainer a year later) can see why things are the way they are before
changing them, and so the same debate doesn't have to happen twice.

## How to add one

Copy the newest record, give it the next number and a short name
(`0005-something.md`), and fill in the sections: **Context** (the situation
and what forced a choice), **Decision** (one or two sentences), **Why**,
**Trade-offs** or **Consequences**, and **Alternatives considered** if there
were any. Keep it to about a page, in plain English. Set **Status** to
`Proposed` in your pull request; it becomes `Accepted` when merged. Records
aren't edited after the fact: if a decision changes, write a new record that
replaces the old one, and change the old one's status to `Replaced by 000N`.

## Index

| Number | Decision | Status |
|---|---|---|
| [0001](0001-rust.md) | Write Flockbar in Rust | Accepted |
| [0002](0002-no-conversation-content.md) | Never read conversation content | Accepted |
| [0003](0003-local-only.md) | Talk only to this computer | Accepted |
| [0004](0004-opt-in-timeline.md) | An opt-in, local-only timeline of agent activity | Accepted |
