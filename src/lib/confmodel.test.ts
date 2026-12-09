import assert from "node:assert";
import { parseTree, dirs, blocks, addDirective, setDirective, setBlockArgs, removeNode, removeNodes, addBlock, getKv, setKv, removeKv, listKv, detectForm, joinArgs } from "./confmodel.ts";

const NGX = `# main site
server {
    listen 80;
    listen [::]:80;
    server_name example.com www.example.com;  # public names
    root /var/www/example;

    location / {
        try_files $uri $uri/ =404;
    }
    location ~ \\.php$ {
        fastcgi_pass unix:/run/php/php8.3-fpm.sock;
    }
}
`;

// ---- nginx parse
let p = parseTree(NGX, "nginx");
assert.ok(!p.error, p.error);
let server = blocks(p.root!)[0];
assert.equal(server.name, "server");
assert.deepEqual(dirs(server, "server_name", "nginx")[0].args, ["example.com", "www.example.com"]);
assert.equal(dirs(server, "listen", "nginx").length, 2);
assert.deepEqual(blocks(server).map((b) => b.raw), ["/", "~ \\.php$"]);

// ---- nginx edits keep everything else byte-for-byte
let t = setDirective(NGX, dirs(server, "root", "nginx")[0], "nginx", "/srv/new");
assert.equal(t, NGX.replace("root /var/www/example;", "root /srv/new;"));
t = setDirective(NGX, dirs(server, "server_name", "nginx")[0], "nginx", joinArgs(["a.test", "b.test"]));
assert.ok(t.includes("server_name a.test b.test;  # public names"), "trailing comment kept");

t = addDirective(NGX, server, "nginx", "client_max_body_size", "64m");
assert.ok(t.includes("    root /var/www/example;\n    client_max_body_size 64m;\n"), "added after the last directive, same indent");
assert.ok(!parseTree(t, "nginx").error);

t = removeNode(NGX, dirs(server, "listen", "nginx")[1]);
assert.ok(!t.includes("[::]:80"));
assert.equal(t.split("\n").length, NGX.split("\n").length - 1, "whole line removed");

const loc = blocks(server)[0];
t = setBlockArgs(NGX, loc, "nginx", "/app/");
assert.ok(t.includes("location /app/ {"));
t = removeNode(NGX, blocks(server)[1]);
assert.ok(!t.includes("fastcgi_pass") && !parseTree(t, "nginx").error);

t = addBlock(NGX, server, "nginx", "location", "/api", [["proxy_pass", "http://127.0.0.1:3000"]]);
assert.ok(t.includes("    location /api {\n        proxy_pass http://127.0.0.1:3000;\n    }\n}"), t);
const re = parseTree(t, "nginx");
assert.equal(blocks(blocks(re.root!)[0]).length, 3);

// inline block, empty block, empty file
t = addDirective("server { listen 80; }\n", blocks(parseTree("server { listen 80; }\n", "nginx").root!)[0], "nginx", "root", "/x");
assert.equal(t, "server { listen 80; root /x; }\n");
const empty = "server {\n}\n";
t = addDirective(empty, blocks(parseTree(empty, "nginx").root!)[0], "nginx", "listen", "80");
assert.equal(t, "server {\n    listen 80;\n}\n");
t = addBlock("", parseTree("", "nginx").root!, "nginx", "server", "", [["listen", "80"]]);
assert.ok(t.startsWith("server {\n    listen 80;\n}"), t);

// quoting, ${vars}, errors
p = parseTree('add_header X-Name "hello world";\nset $a ${b}c;\n', "nginx");
assert.deepEqual(p.root!.children[0].args, ["X-Name", "hello world"]);
assert.ok(p.root!.children[1].args.includes("${b}c"));
assert.ok(parseTree("server {\n listen 80;\n", "nginx").error, "unclosed block");
assert.ok(parseTree("listen 80\n}", "nginx").error, "stray brace");
assert.equal(joinArgs(["a b", "c"]), '"a b" c');

// ---- apache
const APA = `<VirtualHost *:80>
    ServerName example.com
    ServerAlias www.example.com
    DocumentRoot "/var/www/my site"
    <Directory /var/www/my site>
        Options Indexes FollowSymLinks
        AllowOverride None
    </Directory>
    ErrorLog \${APACHE_LOG_DIR}/error.log
</VirtualHost>
`;
p = parseTree(APA, "apache");
assert.ok(!p.error, p.error);
const vh = blocks(p.root!)[0];
assert.equal(vh.raw, "*:80");
assert.deepEqual(dirs(vh, "documentroot", "apache")[0].args, ["/var/www/my site"], "case-insensitive names, quoted value");
const dir = blocks(vh)[0];
assert.equal(dir.name, "Directory");
t = setDirective(APA, dirs(dir, "AllowOverride", "apache")[0], "apache", "All");
assert.ok(t.includes("        AllowOverride All\n"));
t = addDirective(APA, vh, "apache", "ServerAdmin", "me@x.com");
assert.ok(t.includes("error.log\n    ServerAdmin me@x.com\n</VirtualHost>"), "added after the last directive, same indent");
assert.ok(!parseTree(t, "apache").error);
t = setBlockArgs(APA, vh, "apache", "*:8080");
assert.ok(t.startsWith("<VirtualHost *:8080>\n"));
t = removeNodes(APA, [dirs(vh, "ServerName", "apache")[0], dirs(vh, "ServerAlias", "apache")[0]]);
assert.ok(!t.includes("ServerName") && !t.includes("ServerAlias") && !parseTree(t, "apache").error);
t = addBlock(APA, vh, "apache", "Location", "/admin", [["Require", "ip 10.0.0.0/8"]]);
assert.ok(t.includes("    <Location /admin>\n        Require ip 10.0.0.0/8\n    </Location>\n</VirtualHost>"), t);
assert.ok(parseTree("<VirtualHost *:80>\nServerName a\n", "apache").error);
assert.ok(parseTree("<A>\n</B>\n", "apache").error);
p = parseTree("Header set X-A \\\n  b\nListen 80\n", "apache");
assert.equal(p.root!.children.length, 2, "continuation lines join");

// ---- key/value
const INI = "[PHP]\nmemory_limit = 128M\n;max_input_vars = 1000\nexpose_php = On\n\n[Date]\n;date.timezone =\n";
assert.equal(getKv(INI, "ini", "PHP", "memory_limit"), "128M");
assert.equal(getKv(INI, "ini", "PHP", "max_input_vars"), undefined, "commented out is not set");
let o = setKv(INI, "ini", "PHP", "memory_limit", "512M");
assert.ok(o.includes("memory_limit = 512M\n"));
o = setKv(INI, "ini", "PHP", "max_input_vars", "5000");
assert.ok(o.includes(";max_input_vars = 1000\nmax_input_vars = 5000\n"), "added under the documented example");
o = setKv(INI, "ini", "Date", "date.timezone", "UTC");
assert.ok(o.includes("[Date]\n;date.timezone =\ndate.timezone = UTC"));
o = setKv("a = 1\n", "ini", "www", "pm", "static");
assert.ok(o.endsWith("[www]\npm = static\n"));
o = setKv("memory_limit=1G\n", "ini", null, "memory_limit", "2G");
assert.equal(o, "memory_limit=2G\n", "keeps the file's own separator");
o = removeKv(INI, "ini", "PHP", "expose_php");
assert.ok(!o.includes("expose_php"));
assert.equal(listKv(INI, "ini").length, 2);

const SSH = "Port 22\nPasswordAuthentication yes\nMatch User bob\n  PasswordAuthentication no\n";
assert.equal(getKv(SSH, "space", null, "passwordauthentication"), "yes", "keys are case-insensitive, Match is its own scope");
o = setKv(SSH, "space", null, "PasswordAuthentication", "no");
assert.ok(o.startsWith("Port 22\nPasswordAuthentication no\nMatch User bob\n  PasswordAuthentication no\n"));

const MY = "[client]\nport = 3306\n[mysqld]\n#max_connections = 100\n";
o = setKv(MY, "eq", "mysqld", "port", "3307");
assert.ok(o.includes("[client]\nport = 3306\n") && o.includes("[mysqld]\n#max_connections = 100\nport = 3307"));

// unspecified section = anywhere in the file (php.ini); for sshd, never inside a Match block
assert.equal(getKv(INI, "ini", undefined, "expose_php"), "On");
assert.equal(setKv(INI, "ini", undefined, "memory_limit", "1G").includes("memory_limit = 1G"), true);
o = setKv(SSH, "space", undefined, "X11Forwarding", "no");
assert.ok(o.indexOf("X11Forwarding no") < o.indexOf("Match User bob"), o);
assert.equal(getKv(SSH, "space", undefined, "PasswordAuthentication"), "yes");
o = setKv(INI, "ini", undefined, "display_errors", "Off");
assert.ok(o.indexOf("display_errors = Off") > o.indexOf("expose_php") && o.indexOf("display_errors") < o.indexOf("[Date]"), "new php.ini keys go in [PHP]");
assert.equal(setKv("a = 1\n", "eq", undefined, "b", "2"), "a = 1\nb = 2\n");

// ---- detection
const kvForm = (path: string, text: string) => {
  const f = detectForm(path, text);
  if (f?.kind !== "kv") throw new Error(`expected a key/value form for ${path}`);
  return f;
};
const treeForm = (path: string, text: string) => {
  const f = detectForm(path, text);
  if (f?.kind !== "tree") throw new Error(`expected a tree form for ${path}`);
  return f;
};
assert.deepEqual(detectForm("/etc/nginx/sites-available/x", "server {}"), { kind: "tree", syntax: "nginx" });
assert.deepEqual(detectForm("/etc/apache2/sites-available/x.conf", ""), { kind: "tree", syntax: "apache" });
assert.equal(kvForm("/etc/php/8.3/fpm/php.ini", "").target!.id, "php-fpm");
assert.equal(kvForm("/etc/redis/redis.conf", "").style, "space");
assert.equal(kvForm("/etc/ssh/sshd_config", "").target!.id, "sshd");
assert.equal(kvForm("/etc/systemd/system/app.service", "").style, "ini");
assert.equal(kvForm("/var/www/app/.env", "").style, "eq");
assert.equal(detectForm("/etc/hosts", ""), null);
assert.equal(treeForm("/srv/vhost.conf", "<VirtualHost *:80>\n</VirtualHost>").syntax, "apache");
assert.equal(treeForm("/srv/site.conf", "server {\n listen 80;\n}\n").syntax, "nginx");

console.log("confmodel tests passed");
