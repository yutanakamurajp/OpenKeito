# 0001. Record design decisions as ADRs

Status: Accepted

## Context

The reasons for OpenKeito's design decisions were kept only in the maintainers' working
plan, which is not part of the public repository. A reader of the public sources, and an
AI assistant working on the code, could see what the code does but not why. AI assistants take
part in writing the code, so what a person decided, and why, has to be written down where
both can read it.

## Decision

From now on a design decision of the kinds listed in [README.md](README.md) gets an ADR in
`docs/adr/`, in the same change that makes it.

## Consequences

- Good: the reason for a decision is next to the code, in the public repository, and an
  assistant can be told to read it; a later change can supersede a decision knowingly.
- Bad: a little more to write with each such change; the rule asks for judgement about what
  counts as a design decision.
- Open questions: earlier decisions are not written back (their reasons stay in the
  CHANGELOG and `docs/`); whether some of them should be, one by one, is decided when one
  of them is reopened.

## Decided by and use of AI

Decided by the maintainer on 2026-12-18. AI drafted this page and the rules in
[AGENTS.md](../../AGENTS.md) and [CONTRIBUTING.md](../../CONTRIBUTING.md); the maintainer
reviewed and approved them.
