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
| **Ask me first** | Every change waits for your approval. Unanswered requests expire after 4 minutes. |
| **Allow safe changes** | Service start, stop and restart, and file edits run directly (the previous version of an edited file is kept). Running a command still asks first. |

Whatever the level:

- Running a shell command always asks for approval.
- Private keys, `/etc/shadow` and `.env` files cannot be read by agents.
- Everything an agent does is recorded in the activity log and listed under **Settings → AI agents**.
- The token can be replaced at any time with **New token**. Agents that EdgePane set up get the new token automatically.

## Approving a request

When your AI client supports MCP form elicitation, the approval appears in the conversation. Read the action, target server and whether it needs root access before giving a decision. EdgePane also keeps the request in the notification bell. If the request still needs your attention, EdgePane displays an approval panel. On Windows, a background notification opens the relevant request when clicked.

Select **Approve once** or **Decline**. Approval applies to that request, and clicking from another surface cannot run it a second time. Activity shows the approval decision, the execution stage and the final outcome. An approved command or package installation that takes longer than a few seconds returns a job ID. The agent can use `agent_job_status` in the same MCP session to check progress and retrieve the result. If the session ends, check Activity for the final outcome.

For package problems, `package_diagnostics` reads disk usage, package processes and systemd jobs without requesting sudo. On APT servers, `install_package` can install a package and verify its systemd unit after a single approval.

## How it is protected

- The endpoint listens on `127.0.0.1` only (default port 47831, changeable, 1024 or higher).
- Every request needs the bearer token, and requests that carry a browser `Origin` header are refused, so a web page cannot reach it even with a leaked token.
- Changes are blocked entirely at the "Look only" level.
