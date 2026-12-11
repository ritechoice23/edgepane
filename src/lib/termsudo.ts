// Pure helpers for the terminal's sudo prompt and its "become another user" shortcuts.

// eslint-disable-next-line no-control-regex
const ANSI = /\x1b\[[0-?]*[ -/]*[@-~]|\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b[()][A-Za-z0-9]|\x1b[=>]/g;

/** Terminal output as plain text: colour and cursor codes removed, carriage returns dropped. */
export const stripAnsi = (s: string) => s.replace(ANSI, "").replace(/\r/g, "");

const SUDO_PROMPT = /(?:\[sudo\]\s+)?password for ([A-Za-z0-9._$-]+):\s*$/i;

/**
 * The user sudo is asking a password for, when the output ends with sudo's prompt
 * (`[sudo] password for alice:`); null when it does not. Only the end of the text counts, so an old prompt that
 * scrolled by never matches.
 */
export function sudoPromptUser(output: string): string | null {
  const m = SUDO_PROMPT.exec(stripAnsi(output).slice(-200));
  return m ? m[1] : null;
}

/** A name that is safe to type into a shell as an account name. */
export const safeUserName = (u: string) => /^[A-Za-z0-9_][A-Za-z0-9._$-]{0,31}$/.test(u);

/**
 * The command that opens a login shell as `user`: `sudo -iu user` (plain `sudo -i` for root), or `su - user` when
 * already root. Null for a name that is not safe to type. A leading space keeps it out of the shell history.
 */
export function switchUserCommand(user: string, isRoot: boolean): string | null {
  if (!safeUserName(user)) return null;
  if (isRoot) return ` su - '${user}'`;
  return user === "root" ? " sudo -i" : ` sudo -iu '${user}'`;
}

/** Tool launches keep their own command or working directory. Plain terminals follow the chosen account. */
export function terminalStartupCommand(
  { cmd, cwd }: { cmd?: string; cwd?: string },
  account: { user: string; isRoot: boolean },
  selectedUser: string | null,
): string | undefined {
  if (cmd !== undefined || cwd || !selectedUser || selectedUser === account.user) return cmd;
  return switchUserCommand(selectedUser, account.isRoot)?.trim();
}
