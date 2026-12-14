# Websites and deploys

**Websites** is the one window for a site on a server: where it is served, how it gets its code and how to go back. It deploys a Git project, whatever it is built with, and keeps it up to date. Open it from the dock or from Search.

## The window

- **One list.** Every website on the server is on the left, with its deploy state (live, failed, rolled back, paused). Below them, **Projects without a website** lists code a deploy fetched that no domain points at yet.
- **A website with deploys** has Overview, History, Scripts, Environment and Settings. Overview holds the deploy status, the website (address, on or off, HTTPS, web server config and logs) and the project.
- **A website without deploys** shows the website, and **Set up deploys…** reads the folder and proposes settings. Nothing changes until you confirm.
- **New** offers a website from a repository (pick it from GitHub, review what was found, deploy) or a blank website. A project that has no domain yet gets **Put it on a domain…**, which adds the web server settings for it and serves the folder it already has.
- Right-click a row for deploy, restart, config, files, terminal, on or off, HTTPS and removing the deploy setup.
- The old Deployments window is gone; `Deploy` on a website card became this window.

## What it does

- **Any stack.** The detector (`src-tauri/src/detect.rs`) reads the top of the repository and proposes how to build and run it: Node frameworks, PHP (Laravel, Symfony, WordPress), Python (Django, FastAPI, Flask), Ruby, Go, Rust, Java, .NET, Elixir, Docker and Compose, static sites and generators, and a `Procfile` for anything else. Every proposal is editable.
- **Four ways to serve:** static files, an app process behind the web server, PHP, or a container.
- **Stage scripts.** `before_install`, `install`, `build`, `release` (migrations), `start`, `after_deploy` and `on_failure` are multi-line shell scripts, run with `sh -e` in the project folder as the site's owner. "Run a command" runs one-offs in the same place.
- **Rollback.** A failed build, restart or health check puts the previous commit back (`git reset --keep`, never `--hard`) and rebuilds it. You can also roll back to any earlier deploy; that pauses automatic deploys until the next deploy by hand, so the commit you left does not return on its own.
- **Automatic deploys.** An optional cron job on the server checks the branch (every 1 to 59 minutes, or hourly) and deploys new commits. It works with EdgePane closed and needs no inbound ports. A commit that failed is not retried until a newer one appears.
- **Existing sites.** Choosing a website runs a read-only inspection: the repository at or above its folder, the owner, and the program listening on its port (a systemd service, PM2, Docker or a bare process). An existing service or PM2 app is restarted as it is, never rewritten or migrated. Nothing changes until you press **Set up**.

## What a site needs on the server

Settings has a **What this site needs on the server** group, filled in before the first deploy and again whenever the runtime, version, way of serving, account or databases change. It looks at the server as the account the site runs as (so Node installed only for that account with nvm or Volta counts) and changes nothing. Each need shows **Installed**, **Missing**, **Check** or **Optional**, with a button when there is something to do:

- Git, and the runtime the project uses (Node.js and npm, Python and pip, Ruby and Bundler, Go, Java, .NET, Elixir). Installed from the system's packages on Debian, Ubuntu, Fedora, RHEL and similar. The version is checked against what the project asks for; a different version suggests mise.
- mise, a version manager that installs the exact runtime for this account only, with no administrator rights. Optional.
- Docker and Compose for container sites. PostgreSQL, MySQL or MariaDB and Redis when the project uses them: installed, or started if installed but stopped. MongoDB is reported but not installed from here.

Installing programs needs administrator rights, so those buttons wait for Sudo to be turned on in the top bar. Only things on a fixed list can be installed; nothing typed in is ever run. Installs are audited. A deploy that fails with "not found" points back to this list.

## A site inside a repository

Not every repository has its website at the top (a monorepo might keep it in `apps/web`, or `frontend`). **Website folder in the repository** (`appDir` in the spec) is that folder, relative to the top. It is asked for when you get the code from a repository, where the detected project type updates as you type, and it can be changed later in Settings → Source.

Git always works at the top of the repository (the whole repository is fetched and rolled back together). Every stage, the app's service and its working folder, and **Folder to publish** are relative to the website folder. A folder that is not in the repository says so instead of failing in a build.

## Supervisors

New apps run as a **systemd service** (`edgepane-<site>.service`, as the site's owner). The owner may run only `systemctl restart` and `is-active` for that one unit, through a validated file in `/etc/sudoers.d`. PM2 is used only for an app that already runs under it, or when chosen.

## On the server

Everything lives in `/var/lib/edgepane/deploy/<site>/`: `spec.json`, `run.sh`, the stage scripts, `env` and `env.sh` (mode 600), `last.status`, `history.log`, `last.log`, `pinned` and `bad.sha`. The desktop keeps no deploy state, so a second computer sees the same sites. **Remove deploy setup** deletes that folder, the service EdgePane created, its sudoers file and the cron job. The code and the website are left alone.

## Limits for now

- Repositories must be reachable without a password (public, or access already set up on the server). GitHub sign-in and a repository picker come next.
- A folder that is not a Git repository cannot be connected yet.
- Runtimes use the server's own tools unless a version manager (`mise`) is installed for the account.
- The deploy script has been run end to end against a local repository (deploy, failed build, rollback) in the tests, but not yet against a real remote server.

## GitHub accounts

Accounts are managed in **Settings → Connections**. Settings is a page of its own (under the title bar, with a Back button), and this section is app-level, not part of any server's desktop: Home and every server open the same list, and the **GitHub** button in Websites jumps to it. It is a list of accounts with **Repositories…**, **Update on servers** and **Disconnect…**; each opens a dialog. **Disconnect** asks you to type the account name, and lists the websites that lose their copy.

Signing in leads straight on to choosing repositories: when an app sign-in has nothing shared yet, EdgePane opens GitHub's install page by itself and continues as soon as repositories are chosen (**Skip for now** carries on without). It lists each account with what EdgePane can read through it (and **Choose repositories** at GitHub when nothing is shared yet), which websites use it, **Update on servers**, and **Disconnect**. Websites, and anything later that needs an outside account, use the same list.

**GitHub** in the toolbar (or the first screen of **New**) connects an account once; every server and site can then use it.

- **Pick, don't paste.** With an account connected, New lists its repositories (newest push first, searchable), then its branches, and says what kind of project it found by reading the top of the repository through the GitHub API. Nothing is cloned or installed until you press **Get the code**. A pasted address still works for any host.
- **Two ways to connect.** *Continue with GitHub* uses GitHub's device sign-in (a short code you approve in the browser, no secret in the app). It uses the EdgePane GitHub App (`github.com/apps/edgepane`, Contents read-only, device flow on, token expiry off, no webhook). Its public Client ID is built in; `EDGEPANE_GITHUB_CLIENT_ID` and `EDGEPANE_GITHUB_APP_SLUG` override it for a fork with its own app. A pasted fine-grained token with **Contents: Read-only** works the same way afterwards. Classic tokens are accepted with a warning, because they can write to everything.
- **Where the token lives.** In the encrypted vault (`git:github:<login>`). The list of accounts, and which sites hold a copy, is `git-accounts.json` in the data folder and holds no secrets. The token is never shown, never in a command line, a remote address, job output or the audit log; it reaches a server on stdin.
- **On a server.** Only a site that uses the account gets a copy: the file `cred` in its state folder, mode 600, owned by the account that deploys. Git reads it through `credential.helper=store --file=`, so the poller works with EdgePane closed. A first clone of a private repository uses a temporary file the server makes and deletes when the clone ends. **Settings → Repository access** switches a site between the server's own access and an account.
- **Change or disconnect.** *Update on servers* sends the current token to every site that has a copy. *Disconnect* deletes the token here and the copy on each server; a server that is not connected is remembered and cleaned up the next time the Connections window opens while it is connected. Revoke the app at GitHub too if the token may have leaked.

### Limits

- A compromised server leaks read-only access to the repositories the account may read. That is the cost of fetching without the desktop.
- An app sign-in whose token expires (GitHub's default is eight hours) is flagged, because the copies on servers would stop working. The app was registered on 14 December 2026 with expiry off. GitHub says that from 5 January 2027 newly registered apps can only issue expiring tokens, so a fork that registers its own app after that date needs token refresh (not built) or pasted tokens that do not expire.
- The device sign-in start was checked against github.com (it returns a code for this Client ID); finishing a sign-in, listing repositories and fetching with the token have not been run against GitHub. The other GitHub calls are tested against a local imitation of the API, not against github.com. `GET /user/repos` and git over HTTPS with a user token are used as documented for fine-grained tokens, but have not been run against a real GitHub App token.
