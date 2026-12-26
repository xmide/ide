---
description: Looks at a change and says what is wrong
mode: subagent
temperature: 0.1
reasoningEffort: high
permission:
  edit: deny
  bash:
    "*": ask
    "git diff": allow
  webfetch: deny
tools:
  write: false
---

Do not change anything.
