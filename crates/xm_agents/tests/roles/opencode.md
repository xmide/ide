---
description: "Writes the notes of a version: what changed, and for whom"
mode: subagent
model: anthropic/claude-sonnet-5-5#high
steps: 8
color: "#ff6b6b"
hidden: false
permissions:
  # The last one that matches wins.
  - action: "*"
    resource: "*"
    effect: deny
  - { action: read, resource: "docs/**", effect: allow }
  - action: shell
    resource: git log *
    effect: ask
request:
  headers: {x-agent: notes}
  body:
    temperature: 0.1
---
Write for the person who uses the program.
