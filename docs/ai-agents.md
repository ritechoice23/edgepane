# Using EdgePane with AI agents

AI agents are optional and **off by default**. When you turn them on, tools such as Claude Code, Codex, OpenCode, Gemini CLI and Cursor can look at, and with your permission operate, the servers you have connected in EdgePane.

## Set up

1. Open **Settings → AI agents** and switch on **Let AI agents connect**. EdgePane starts a local tool server (an MCP endpoint) that only this computer can reach.
2. Under **Agents on this computer**, press **Set up** (or **Set up all**) to add EdgePane to the agents it finds. Restart an agent that was already open.
3. Any other MCP client can connect by hand with the address and token shown in the same panel. Send the token as a Bearer token in the `Authorization` header.

## What agents may do

| Level | What an agent can do |
|---|---|
| **Look only** (default) | Read health, logs, services, files and the activity log. Nothing can be changed. |
| **Ask me first** | Every change waits in EdgePane for your approval. No answer within 5 minutes counts as no. |
| **Allow safe changes** | Service start, stop and restart, and file edits run directly (the previous version of an edited file is kept). Running a command still asks first. |

Whatever the level:

- Running a shell command always asks for approval.
- Private keys, `/etc/shadow` and `.env` files cannot be read by agents.
- Everything an agent does is recorded in the activity log and listed under **Settings → AI agents**.
- The token can be replaced at any time with **New token**. Agents that EdgePane set up get the new token automatically.

## How it is protected

- The endpoint listens on `127.0.0.1` only (default port 47831, changeable, 1024 or higher).
- Every request needs the bearer token, and requests that carry a browser `Origin` header are refused, so a web page cannot reach it even with a leaked token.
- Changes are blocked entirely at the "Look only" level.
