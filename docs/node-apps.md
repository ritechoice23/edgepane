# Node apps (PM2)

The **Node (PM2)** app lists the Node apps a server runs with [PM2](https://pm2.keymetrics.io/), lets you control them, and starts new ones. Nothing is installed on the server for this to work: EdgePane runs `pm2` over your SSH connection and reads PM2's own JSON.

## What it finds

- Node, npm and PM2, wherever they are installed: the system, nvm, Volta or the account's own npm folder.
- Every account that runs PM2. PM2 keeps a separate list of apps per account, so pick the account at the top. Looking at other accounts needs sudo; without it you see your own apps.
- For each app: status, uptime, restarts, CPU and memory, the folder and file it runs, its Git revision, the ports it listens on, and which of your websites forward to it.

## Controlling apps

- Restart, reload (no downtime for cluster apps), stop, start and delete.
- Logs (output and errors), details, and the environment the app runs with. Values that look like passwords, keys or tokens are hidden.
- Cluster apps can change their number of workers.
- **Redeploy** pulls the latest code, installs, builds and reloads. If `git pull` does not apply cleanly nothing is changed and the app keeps running.
- **Add a domain** opens Websites with the app's port filled in.

## Surviving a reboot

PM2 only brings apps back after a reboot when two things are true: the list is saved (**Save list**) and a system service starts PM2 at boot (**Turn on**). The app warns when either is missing, when what runs differs from what is saved, and when PM2 is stopped but has a saved list (**Bring them back**).

## Starting apps

- **Start an app** runs an app that is already in a folder on the server. It can work out how to start from the folder (a PM2 config file, an npm `start` script, the `main` file), or you can choose an npm script, a file or a config file. Options: cluster mode, memory limit, restart policy, environment variables (paste a `.env`), install dependencies, a build command, and saving the settings as `ecosystem.config.cjs`.
- **A new Node site** is created in Websites: choose the **Node app** type, enter the repository, and EdgePane clones it, builds it, starts it under PM2 as your account, keeps it across reboots and puts your domain in front of it. Turn *Run the app with PM2* off to only set up the domain for an app that something else runs.
- If PM2 (or Node.js) is missing, the app offers to install it. Node.js comes from the server's package manager, so its version is the one your distribution ships.

## Good to know

- An app runs as the account you pick in the Node (PM2) app, and a new Node site runs as the account you are signed in as. Only with root as that account does it run as root.
- A saved `ecosystem.config.cjs` contains the environment variables you entered, in plain text. Keep it out of Git.
- Alerts: an app that PM2 gave up on, or that keeps crashing and restarting, raises an alert for the account you are signed in as.
