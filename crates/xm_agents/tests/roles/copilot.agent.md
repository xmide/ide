---
name: Text checker
description: Checks the texts that a user reads
tools: ['read', 'search', "texts/*"]
model: some-model
user-invocable: false
mcp-servers:
  texts:
    type: local
    command: texts-server
    env:
      TOKEN: ${{ secrets.COPILOT_MCP_TEXTS }}
metadata:
  team: words
---

Look for words that nobody uses.
