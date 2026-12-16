---
title: "How to give an AI agent access to your server safely"
description: "Agents are useful for looking around a server and risky when they can change it. Here are the access levels, what stays blocked at every level, and how approval works."
publishedAt: "2026-12-16"
category: "Security"
---

An AI coding agent that can read your server's logs will often find the problem faster than you will. An agent that can also run commands as root can cause one faster than you can stop it. The useful question is not whether to give an agent access. It is how much, and what you can see afterwards.

EdgePane lets tools such as Claude Code, Codex, OpenCode, Gemini CLI and Cursor look at the servers you have connected, and operate them with your permission. The feature is off by default. This post explains the controls.

## How the connection works

When you switch on **Let AI agents connect** in **Settings → AI agents**, EdgePane starts a local tool server, an [↗](https://modelcontextprotocol.io/) **Model Context Protocol (MCP)** endpoint. It listens on `127.0.0.1` only, so only your own computer can reach it. The default port is 47831 and you can change it.

Every request must carry a bearer token. Requests that include a browser `Origin` header are refused, so a web page cannot talk to the endpoint even if the token leaks. You can replace the token at any time with **New token**, and agents that EdgePane set up pick up the new one automatically.

## Three access levels

| Level | What an agent can do |
|---|---|
| **Look only** (default) | Read health, logs, services, files and the activity log. Nothing can be changed. |
| **Ask me first** | Every change waits for your approval. Unanswered requests expire after 4 minutes. |
| **Allow safe changes** | Service start, stop and restart, and file edits run directly. The previous version of an edited file is kept. Running a command still asks first. |

Start at **Look only**. Ask the agent to diagnose a slow site or explain a log. You learn how it behaves without risking a change. Move to **Ask me first** when you want it to propose fixes you review one by one. Use **Allow safe changes** only where an unexpected restart or file edit would be cheap to undo.

## What stays blocked at every level

Whatever the level:

- Running a shell command always asks for approval.
- Private keys, `/etc/shadow` and `.env` files cannot be read by agents.
- Everything an agent does is recorded in the activity log and listed under **Settings → AI agents**.

Those rules mean that even the most permissive setting does not hand over your secrets or let the agent run arbitrary commands silently.

## Approving a request

When your AI client supports MCP form elicitation, the approval appears in the conversation. EdgePane also keeps the request in the notification bell and shows an approval panel if it still needs you. On Windows, a background notification opens the request when you click it.

Read three things before you decide: the action, the target server, and whether it needs root. Then choose **Approve once** or **Decline**. Approval covers that request only, and clicking from another place cannot run it a second time. Activity records the decision, the stage of execution and the outcome.

Long jobs, such as installing a package, return a job ID, and the agent can check progress with `agent_job_status` in the same session. If the session ends, the final result is in Activity.

## A sensible setup

1. Turn agents on and set up one tool, not all of them.
2. Leave the level on **Look only** for a week.
3. Review Activity to see what the agent actually asked for.
4. Move to **Ask me first** for servers where changes are routine.
5. Keep production servers on **Look only** unless you have a specific reason.

EdgePane is a public preview. Try the agent features on a non-production server first.

[↗](https://github.com/ritechoice23/edgepane/blob/main/docs/ai-agents.md) **EdgePane AI agents guide** has the full setup steps and protections.
