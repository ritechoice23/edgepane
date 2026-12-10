// Run: node src/views/repoCheck.test.ts
import assert from "node:assert/strict";
import { affected, fixKey, fixTouches, issuesFor } from "./repoCheck.ts";

const ppa = { uri: "https://ppa.launchpadcontent.net/ondrej/php/ubuntu", section: null };
const main = { uri: "http://archive.ubuntu.com/ubuntu", section: null };
const epel = { uri: "(from mirror list)", section: "epel" };

const renamed = { id: "apt-accept-release-change", target: null, repos: ["https://PPA.launchpadcontent.net/ondrej/php/ubuntu/"] };
const gone = { id: "disable-repo", target: "https://old.example.com/apt", repos: ["https://old.example.com/apt"] };
const dnf = { id: "dnf-clean", target: null, repos: ["epel"] };
const global = { id: "dpkg-configure", target: null, repos: [] };

// addresses match regardless of case and a trailing slash
assert.equal(fixTouches(renamed, ppa), true);
assert.equal(fixTouches(renamed, main), false);
// a dnf section matches by its name
assert.equal(fixTouches(dnf, epel), true);
assert.equal(fixTouches(dnf, ppa), false);
// a fix that is about the whole system marks no row
assert.equal(fixTouches(global, ppa), false);
// a .sources entry may list several addresses
assert.equal(fixTouches(gone, { uri: "https://x.example.com/a https://old.example.com/apt/", section: null }), true);
// an empty address never matches an empty key
assert.equal(fixTouches({ repos: [""] }, { uri: "", section: null }), false);

assert.deepEqual(issuesFor([renamed, gone, global], ppa), [renamed]);
assert.notEqual(fixKey(gone), fixKey({ ...gone, target: "https://other.example.com/apt" }));
assert.equal(fixKey(renamed), "apt-accept-release-change|");
assert.equal(affected({ repos: ["https://a.example.com/x", "https://a.example.com/y", "epel"] }), "a.example.com, epel");

console.log("repo check tests passed");
