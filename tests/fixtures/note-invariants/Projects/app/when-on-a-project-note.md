---
type: project
scope: app
summary: pair every schema change with its migration
created: 2026-12-20
tags: [agent-memory]
applies_when: when a migration is ready
---

# Checked out on a project

Pair every schema change with its migration in the same pull request.

**Why:** a rollout that ships one without the other breaks the running service.
