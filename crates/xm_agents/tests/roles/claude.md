---
# Kept by the team of the shop.
name: schema-reviewer
description: >-
  Reviews changes to the tables of the shop.
  Use it after a migration was written.
tools: Read, Grep, Glob, Bash   # no Edit: it only reads
disallowedTools:
  - Write
  - "Edit"
model: inherit
permissionMode: plan
maxTurns: 12
color: cyan
omitClaudeMd: true

# Servers of its own.
mcpServers:
  - tickets
  - sample-db:
      type: stdio
      command: sample-db-server
      args: ["--read-only", '--port=0']
hooks:
  PreToolUse:
    - matcher: "Bash"
      hooks:
        - type: command
          command: "./scripts/only-select.sh"
experimental:
  cacheTtl: 5m
# Not a key of the tool.
owner: 'the shop''s team'
---

You review migrations.

---

1. Say what is lost.   
2. Say what is locked, and for how long: ¿minutos u horas?

```yaml
name: not-a-field
```
