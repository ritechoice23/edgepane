// Run: node src/lib/termsudo.test.ts
import assert from "node:assert/strict";
import { safeUserName, stripAnsi, sudoPromptUser, switchUserCommand, terminalStartupCommand } from "./termsudo.ts";

assert.equal(sudoPromptUser("[sudo] password for alice: "), "alice");
assert.equal(sudoPromptUser("[sudo] password for alice:"), "alice");
assert.equal(sudoPromptUser("alice@web:~$ sudo ls\r\n[sudo] password for alice: "), "alice");
assert.equal(sudoPromptUser("Sorry, try again.\r\n[sudo] password for deploy.user: "), "deploy.user");
assert.equal(sudoPromptUser("\x1b[1m[sudo] password for bob:\x1b[0m "), "bob");
assert.equal(sudoPromptUser("Password for carol: "), "carol");
// not a sudo prompt, or already answered
assert.equal(sudoPromptUser("Password: "), null);
assert.equal(sudoPromptUser("[sudo] password for alice: \r\nfile1 file2\r\n"), null);
assert.equal(sudoPromptUser("alice@web:~$ "), null);
assert.equal(sudoPromptUser("echo password for alice: done"), null);
assert.equal(sudoPromptUser(""), null);

assert.equal(stripAnsi("\x1b[31mred\x1b[0m\r\n"), "red\n");
assert.equal(stripAnsi("\x1b]0;title\x07text"), "text");

assert.ok(safeUserName("alice"));
assert.ok(safeUserName("www-data"));
assert.ok(safeUserName("John.Doe"));
assert.ok(!safeUserName(""));
assert.ok(!safeUserName("-rf"));
assert.ok(!safeUserName("a b"));
assert.ok(!safeUserName("a;reboot"));
assert.ok(!safeUserName("$(id)"));
assert.ok(!safeUserName("a\nb"));

assert.equal(switchUserCommand("bob", false), " sudo -iu 'bob'");
assert.equal(switchUserCommand("root", false), " sudo -i");
assert.equal(switchUserCommand("bob", true), " su - 'bob'");
assert.equal(switchUserCommand("root", true), " su - 'root'");
assert.equal(switchUserCommand("bob; reboot", false), null);
assert.equal(switchUserCommand("service$USER", false), " sudo -iu 'service$USER'");

const standardAccount = { user: "deploy", isRoot: false };
assert.equal(terminalStartupCommand({}, standardAccount, "app"), "sudo -iu 'app'");
assert.equal(terminalStartupCommand({}, standardAccount, "root"), "sudo -i");
assert.equal(terminalStartupCommand({}, standardAccount, null), undefined);
assert.equal(terminalStartupCommand({}, standardAccount, "deploy"), undefined);
assert.equal(terminalStartupCommand({}, { user: "root", isRoot: true }, "app"), "su - 'app'");
assert.equal(terminalStartupCommand({ cwd: "/var/www" }, standardAccount, "app"), undefined);
assert.equal(terminalStartupCommand({ cmd: "existing command" }, standardAccount, "app"), "existing command");
console.log("terminal sudo helpers ok");
