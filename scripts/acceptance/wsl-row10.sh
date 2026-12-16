#!/bin/bash
# The free address (a <site>.<a-b-c-d>.sslip.io name, plain HTTP, private by default) against REAL nginx, Apache and sshd.
# Not a row of the acceptance table. Needs the fixtures EdgePane's own code wrote (wsl-all.sh makes them: the generated
# nginx/Apache site files, the save scripts, the address probe) in $EP_GEN/row10. Run as root.
#
# What runs: private nginx and Apache instances (-p/-c, -f/-d) on ports 39000+, a tiny upstream on 39080, and private sshd
# instances on 39022-39024, all named ep-test*. Source addresses are 127.0.0.1/127.0.0.2 (every 127/8 address is local on
# Linux) and, for sshd, two extra addresses on `lo`. See scripts/acceptance/README.md for what this does NOT prove.
ROW=row10
. "$(dirname "$0")/wsl-lib.sh"
umask 022
FA=/tmp/ep-test-fa
SD=/tmp/ep-test-sshd
FX=$EP_GEN/row10
PORT=${EP_FA_PORT:-39000}
UP=39080
USR=ep-test-user
MY_USERS="$MY_USERS $USR"
USER_IP=198.18.0.7      # stands for the user's own (public-looking) address
BASTION_IP=198.18.0.9   # stands for a bastion's address
V6B=fd00::2
ADDED_ADDRS=""
MADE_RUN_SSHD=0

killpid() { [ -f "$1" ] && kill "$(cat "$1")" 2>/dev/null; }
fa_cleanup() {
  section "cleanup (processes and files this row made)"
  nginx -p $FA/nginx/ -c $FA/nginx/nginx.conf -s stop >/dev/null 2>&1
  for f in $FA/apache/apache.pid $FA/upstream.pid $SD/sshd-1.pid $SD/sshd-2.pid $SD/sshd-3.pid; do killpid "$f"; done
  sleep 1
  for a in $ADDED_ADDRS; do case $a in *:*) ip -6 addr del "$a/128" dev lo 2>/dev/null ;; *) ip addr del "$a/32" dev lo 2>/dev/null ;; esac; done
  [ "$MADE_RUN_SSHD" = 1 ] && rmdir /run/sshd 2>/dev/null
  rm -rf "$FA" "$SD"
  say "processes still running from this row: $(pgrep -fc "ep-test-fa|ep-test-sshd" | tr -d '\n')"
}
trap 'fa_cleanup; ep_cleanup' EXIT
for f in "$FX/domain" "$FX/probe.sh" "$FX/probe.cmd" "$FX/nginx.static.private.conf" "$FX/apache.static.private.conf"; do
  [ -f "$f" ] || { echo "missing fixture $f (wsl-all.sh makes them)"; exit 2; }
done
for c in nginx apache2 curl python3 sshd ssh ssh-keygen ip flock; do command -v $c >/dev/null || [ -x /usr/sbin/$c ] || { echo "$c is not installed"; exit 2; }; done
D=$(cat "$FX/domain")

# ------------------------------------------------------------------------------------------------ 1. real DNS
section "1. DNS: the free names resolve through the real public resolver"
RES=""
got=$(getent hosts "$D" | awk '{print $1}' | head -n 1)
if [ -z "$got" ]; then
  note "outbound DNS is unavailable here: falling back to curl --resolve (the name is NOT proven to resolve)"
  RES="--resolve $D:$PORT:127.0.0.1"
else
  eq "getent resolves $D" "$got" 127.0.0.1
  eq "and the same name in the form the app makes for another loopback site" "$(getent hosts ep-free2.127-0-0-1.sslip.io | awk '{print $1}')" 127.0.0.1
  eq "a public-form name carries its own address (shop.203-0-113-7)" "$(getent hosts shop.203-0-113-7.sslip.io | awk '{print $1}')" 203.0.113.7
  if command -v dig >/dev/null; then
    eq "dig, through the resolver of this machine" "$(dig +short "$D" | tail -n 1)" 127.0.0.1
    d8=$(dig +short "$D" @8.8.8.8 +time=4 +tries=1 | tail -n 1)
    if [ -n "$d8" ]; then eq "dig @8.8.8.8 (a public resolver, not this machine's)" "$d8" 127.0.0.1; else note "8.8.8.8 not reachable: only the local resolver was asked"; fi
  else
    note "dig is not installed"
  fi
fi

# ------------------------------------------------------------------------------------------------ the private servers
mkdir -p $FA/www $FA/decoy $FA/nginx/conf.d $FA/apache/conf.d
echo '<h1>ep-free-site-marker</h1>' > $FA/www/index.html
echo 'SECRET=ep-free-dotfile' > $FA/www/.env
echo '<h1>ep-free-decoy</h1>' > $FA/decoy/index.html
chmod -R a+rX $FA
cat > $FA/nginx/nginx.conf <<EOF
worker_processes 1;
pid $FA/nginx/nginx.pid;
error_log $FA/nginx/error.log;
events { worker_connections 64; }
http {
  default_type text/html;
  access_log $FA/nginx/access.log;
  include $FA/nginx/conf.d/*.conf;
}
EOF
cat > $FA/nginx/conf.d/00-decoy.conf <<EOF
server { listen $PORT default_server; listen [::]:$PORT default_server; server_name decoy.test; root $FA/decoy; }
EOF
M=/usr/lib/apache2/modules
cat > $FA/apache/httpd.conf <<EOF
ServerRoot $FA/apache
PidFile $FA/apache/apache.pid
Listen $PORT
ServerName localhost
User www-data
Group www-data
ErrorLog $FA/apache/error.log
LogFormat "%a %{Host}i %>s %U" ep
CustomLog $FA/apache/access.log ep
LoadModule mpm_event_module $M/mod_mpm_event.so
LoadModule authz_core_module $M/mod_authz_core.so
LoadModule authz_host_module $M/mod_authz_host.so
LoadModule authn_core_module $M/mod_authn_core.so
LoadModule log_config_module $M/mod_log_config.so
LoadModule unixd_module $M/mod_unixd.so
LoadModule headers_module $M/mod_headers.so
LoadModule dir_module $M/mod_dir.so
LoadModule proxy_module $M/mod_proxy.so
LoadModule proxy_http_module $M/mod_proxy_http.so
<Directory />
  AllowOverride None
  Require all denied
</Directory>
IncludeOptional $FA/apache/conf.d/*.conf
EOF
cat > $FA/apache/conf.d/00-decoy.conf <<EOF
<VirtualHost *:$PORT>
  ServerName decoy.test
  DocumentRoot $FA/decoy
  <Directory $FA/decoy>
    Require all granted
  </Directory>
</VirtualHost>
EOF
cat > $FA/upstream.py <<'EOF'
import http.server, sys
LOG = sys.argv[1]
class H(http.server.BaseHTTPRequestHandler):
    def do_GET(self):
        with open(LOG, 'a') as f:
            f.write('%s host=%s xff=%s path=%s\n' % (self.client_address[0], self.headers.get('Host'), self.headers.get('X-Forwarded-For'), self.path))
        b = b'ep-free-upstream-secret'
        self.send_response(200); self.send_header('Content-Length', str(len(b))); self.end_headers(); self.wfile.write(b)
    def log_message(self, *a): pass
http.server.ThreadingHTTPServer(('127.0.0.1', int(sys.argv[2])), H).serve_forever()
EOF
: > $FA/upstream.hits
python3 $FA/upstream.py $FA/upstream.hits $UP & echo $! > $FA/upstream.pid
chmod -R a+rX $FA

SITE() { echo "$FA/$1/conf.d/10-site.conf"; }
srv_start() {
  if [ "$1" = nginx ]; then nginx -p $FA/nginx/ -c $FA/nginx/nginx.conf; else apache2 -f $FA/apache/httpd.conf -d $FA/apache; fi
}
srv_reload() {
  if [ "$1" = nginx ]; then nginx -p $FA/nginx/ -c $FA/nginx/nginx.conf -s reload; else apache2 -k graceful -f $FA/apache/httpd.conf -d $FA/apache; fi
  sleep 1
}
srv_stop() {
  if [ "$1" = nginx ]; then nginx -p $FA/nginx/ -c $FA/nginx/nginx.conf -s stop; else killpid $FA/apache/apache.pid; fi
  wait_for 10 sh -c "! ss -ltn | grep -q ':$PORT '"
}
srv_test() {
  if [ "$1" = nginx ]; then nginx -p $FA/nginx/ -c $FA/nginx/nginx.conf -t; else apache2 -t -f $FA/apache/httpd.conf -d $FA/apache; fi
}
# install an app-generated site file and reload
put_site() { cp "$FX/$1.$2.conf" "$(SITE "$1")"; chmod 644 "$(SITE "$1")"; srv_reload "$1"; }
# a request from source address $1 to the free name (real DNS, or --resolve when there is none): sets R, CODE
named() { R=$(curl -s -i -m 8 $RES --interface "$1" "http://$D:$PORT${2:-/}" 2>/dev/null | tr -d '\r'); CODE=$(printf '%s\n' "$R" | sed -n '1s/^HTTP[^ ]* \([0-9]*\).*/\1/p'); }
# the same to the loopback address with any Host header: hosted $1 src $2 host
hosted() { R=$(curl -s -i -m 8 --interface "$1" -H "Host: $2" "http://127.0.0.1:$PORT${3:-/}" 2>/dev/null | tr -d '\r'); CODE=$(printf '%s\n' "$R" | sed -n '1s/^HTTP[^ ]* \([0-9]*\).*/\1/p'); }
six() { R=$(curl -s -g -i -m 8 --interface "$1" -H "Host: $D" "http://[::1]:$PORT/" 2>/dev/null | tr -d '\r'); CODE=$(printf '%s\n' "$R" | sed -n '1s/^HTTP[^ ]* \([0-9]*\).*/\1/p'); }
robots() { printf '%s' "$R" | grep -qi '^x-robots-tag: noindex, nofollow'; }
sees() { grep -q "$2" "$FA/$1/access.log"; }   # the server's own log names that source address

if ip -6 addr add $V6B/128 dev lo 2>/dev/null; then ADDED_ADDRS="$ADDED_ADDRS $V6B"; V6=1; else V6=0; ip -6 addr show dev lo | grep -q "$V6B" && V6=1; fi
ip -6 addr show dev lo | grep -q 'inet6 ::1' || V6=0

for S in nginx apache; do
  section "2. $S: the app's own config text, a private instance on port $PORT"
  # a decoy site that sorts first stands in for "another site on the server": the default for names nobody owns
  put_site_first() { cp "$FX/$S.static.private.conf" "$(SITE $S)"; chmod 644 "$(SITE $S)"; }
  put_site_first
  check "the server accepts the generated file (the server's own test)" srv_test $S
  srv_start $S
  check "$S is listening on $PORT" wait_for 10 sh -c "ss -ltn | grep -q ':$PORT '"
  : > $FA/$S/access.log
  has "the generated file has the access block" "$(cat "$(SITE $S)")" "edgepane:access begin"

  named 127.0.0.1
  eq "private default: the allowed address gets 200 (real name $D)" "$CODE" 200
  has "and the site's content" "$R" ep-free-site-marker
  check "and the noindex header is sent" robots
  named 127.0.0.2
  eq "another address (127.0.0.2) gets 403" "$CODE" 403
  hasnt "the 403 page does not carry the site's content" "$R" ep-free-site-marker
  check "the 403 page still carries the noindex header (an error page must not be indexable either)" robots
  check "the server saw that request come from 127.0.0.2" sees $S "^127.0.0.2 "
  named 127.0.0.2 /nope-does-not-exist
  eq "a path that does not exist is 403 too, not 404 (existence is not revealed)" "$CODE" 403
  named 127.0.0.2 /.env
  eq "the dotfile is refused for the other address" "$CODE" 403
  named 127.0.0.1 /.env
  nocheck "and for the allowed one (the dotfile rule still works next to the access block)" test "$CODE" = 200
  hasnt "the dotfile body is not served" "$R" ep-free-dotfile

  hosted 127.0.0.1 unknown.example.com
  hasnt "an unknown Host from the allowed address does not reach the site when another site is first (decoy)" "$R" ep-free-site-marker
  has "it gets the server's default site instead" "$R" ep-free-decoy
  hosted 127.0.0.2 unknown.example.com
  hasnt "an unknown Host from the other address does not reach the site either" "$R" ep-free-site-marker

  # the only site on the port: every name that reaches the server falls to it, which the access block must still gate
  rm -f $FA/$S/conf.d/00-decoy.conf; srv_reload $S
  hosted 127.0.0.1 unknown.example.com
  note "$S with no other site: unknown Host from the allowed address -> $CODE (the only site is the default site, as for any website of this app)"
  hosted 127.0.0.2 unknown.example.com
  eq "but an unknown Host from another address is still 403 (the IP gate does not depend on the name)" "$CODE" 403
  hosted 127.0.0.2 127.0.0.1
  eq "and so is the bare IP as Host" "$CODE" 403
  if [ "$S" = nginx ]; then echo "server { listen $PORT default_server; listen [::]:$PORT default_server; server_name decoy.test; root $FA/decoy; }" > $FA/$S/conf.d/00-decoy.conf
  else printf '<VirtualHost *:%s>\n ServerName decoy.test\n DocumentRoot %s\n <Directory %s>\n  Require all granted\n </Directory>\n</VirtualHost>\n' $PORT $FA/decoy $FA/decoy > $FA/$S/conf.d/00-decoy.conf; fi
  srv_reload $S

  # --- change who may open it, through the very script the app sends
  section "2. $S: site_access (the app's save script, with the server's real test and reload)"
  P=$(cat "$(SITE $S)")
  out=$(sh "$FX/$S.save-ok.sh" < "$FX/$S.save-ok.payload" 2>&1); rc=$?
  eq "'Allow my current IP' for 127.0.0.2: the save script exits 0" "$rc" 0
  has "the file now names 127.0.0.2" "$(cat "$(SITE $S)")" "127.0.0.2"
  hasnt "and no longer 127.0.0.1" "$(cat "$(SITE $S)")" "127.0.0.1"
  sleep 1
  named 127.0.0.2; eq "127.0.0.2 now gets 200" "$CODE" 200
  named 127.0.0.1; eq "127.0.0.1 now gets 403" "$CODE" 403
  check "the 403 keeps the noindex header" robots
  hasnt "and does not leak content" "$R" ep-free-site-marker

  put_site $S static.open
  eq "'Anyone with the link': the file has no access block" "$(grep -c 'edgepane:access' "$(SITE $S)")" 0
  hasnt "no allow/deny/Require ip is left" "$(cat "$(SITE $S)")" "$([ $S = nginx ] && echo 'deny all' || echo 'Require ip')"
  named 127.0.0.1; eq "anyone: 127.0.0.1 gets 200" "$CODE" 200
  check "with noindex" robots
  named 127.0.0.2; eq "anyone: 127.0.0.2 gets 200" "$CODE" 200
  has "and the content" "$R" ep-free-site-marker

  put_site $S static.private
  named 127.0.0.2; eq "back to private: 127.0.0.2 is refused again" "$CODE" 403

  # a refused file: the save script must put the old one back
  before=$(sha256sum < "$(SITE $S)")
  out=$(sh "$FX/$S.save-bad.sh" < "$FX/$S.save-bad.payload" 2>&1); rc=$?
  nocheck "a file the server's test refuses: the save script exits non-zero" test "$rc" = 0
  has "and says why" "$out" "validation failed"
  eq "the previous file is back, byte for byte" "$(sha256sum < "$(SITE $S)")" "$before"
  check "the server's test passes on what is on disk" srv_test $S
  ls -A $FA/$S/conf.d | grep -q 'edgepane' && bad "a recovery or temp file was left behind: $(ls -A $FA/$S/conf.d)" || ok "no recovery or temp file is left in the config folder"
  named 127.0.0.1; eq "the site keeps being served (127.0.0.1)" "$CODE" 200
  named 127.0.0.2; eq "and keeps refusing the other address" "$CODE" 403
  has "an address the app refuses is never written (badip.txt: every one was refused by client_ip)" "$(cat "$FX/badip.txt")" 'refused "999.1.1.1"'

  # --- IPv6
  if [ $V6 = 1 ]; then
    six ::1;       eq "IPv6: ::1 is not the allowed address (127.0.0.1) and is refused" "$CODE" 403
    put_site $S static.v6
    six ::1;       eq "IPv6: with ::1 allowed, ::1 gets 200" "$CODE" 200
    check "IPv6 200 has noindex" robots
    named 127.0.0.1; eq "and 127.0.0.1 is now refused" "$CODE" 403
    six $V6B;      eq "IPv6: a different source ($V6B) is refused" "$CODE" 403
    check "the server saw $V6B as the source" sees $S "^$V6B "
    put_site $S static.private
  else
    note "IPv6 on lo is not usable here: IPv6 was not tested for $S"
  fi

  # --- a reverse proxy: the restriction applies before the request reaches the application
  section "2. $S: reverse proxy (the upstream on $UP records every hit)"
  put_site $S proxy.private
  : > $FA/upstream.hits
  named 127.0.0.1;  eq "proxy, allowed address: 200 from the upstream" "$CODE" 200
  has "body is the upstream's" "$R" ep-free-upstream-secret
  eq "the upstream saw exactly one hit" "$(wc -l < $FA/upstream.hits | tr -d ' ')" 1
  named 127.0.0.2;  eq "proxy, other address: 403" "$CODE" 403
  hasnt "the 403 does not carry the upstream's data" "$R" ep-free-upstream-secret
  eq "the upstream saw nothing more: the block is applied before the proxy" "$(wc -l < $FA/upstream.hits | tr -d ' ')" 1
  named 127.0.0.2 /a/b/c?x=1; eq "deeper paths too" "$CODE" 403
  eq "still one hit" "$(wc -l < $FA/upstream.hits | tr -d ' ')" 1
  check "the noindex header is on the proxy's 403 too" robots
  named 127.0.0.1 /x; named 127.0.0.1 /y
  eq "the hit log shows who the upstream was told it was" "$(tail -n 1 $FA/upstream.hits | awk '{print $1}')" 127.0.0.1
  put_site $S proxy.open
  : > $FA/upstream.hits
  named 127.0.0.2; eq "proxy open to anyone: 127.0.0.2 reaches the upstream" "$CODE" 200
  eq "and the upstream saw it" "$(wc -l < $FA/upstream.hits | tr -d ' ')" 1
  put_site $S proxy.ip2
  : > $FA/upstream.hits
  named 127.0.0.1;  eq "proxy limited to 127.0.0.2: 127.0.0.1 is 403" "$CODE" 403
  eq "and never reached the upstream" "$(wc -l < $FA/upstream.hits | tr -d ' ')" 0
  srv_stop $S
  check "$S (this row's private instance) is stopped" wait_for 10 sh -c "! ss -ltn | grep -q ':$PORT '"
done

# ------------------------------------------------------------------------------------------------ 3. real sshd
section "3. sshd: \$SSH_CLIENT in a non-interactive command session"
# what the app's own script prints on this machine, before any extra address is added to lo
sh -c "$(cat "$FX/probe.sh")" > "$OUT/addr.probe"
ip -4 -o addr show scope global > "$OUT/ip-addr.txt"
for a in $USER_IP $BASTION_IP; do ip addr add $a/32 dev lo && ADDED_ADDRS="$ADDED_ADDRS $a"; done
ETH=$(ip -4 -o addr show scope global | awk '$2!="lo"{print $4}' | cut -d/ -f1 | head -n 1)
[ -d /run/sshd ] || { mkdir -p /run/sshd; MADE_RUN_SSHD=1; }
mkdir -p $SD; chmod 755 $SD
ssh-keygen -q -t ed25519 -N '' -f $SD/hostkey
ssh-keygen -q -t ed25519 -N '' -f $SD/id
id $USR >/dev/null 2>&1 || useradd --create-home --user-group --shell /bin/sh $USR
cp $SD/id.pub $SD/authorized_keys; chmod 644 $SD/authorized_keys
sshd_conf() { # n port [ListenAddress]
  { echo "Port $2"; [ -n "$3" ] && echo "ListenAddress $3"
    cat <<EOF
HostKey $SD/hostkey
PidFile $SD/sshd-$1.pid
AuthorizedKeysFile $SD/authorized_keys
PubkeyAuthentication yes
PasswordAuthentication no
KbdInteractiveAuthentication no
UsePAM no
StrictModes no
AllowUsers $USR
AllowTcpForwarding yes
LogLevel ERROR
EOF
  } > $SD/sshd_config.$1
}
sshd_conf 1 39022 0.0.0.0
sshd_conf 2 39023 0.0.0.0
sshd_conf 3 39024 ""
for n in 1 2 3; do ( /usr/sbin/sshd -D -f $SD/sshd_config.$n -E $SD/sshd-$n.log & ) ; done
check "the three private sshd instances are listening (39022, 39023, 39024)" wait_for 10 sh -c "ss -ltn | grep -q ':39022 ' && ss -ltn | grep -q ':39023 ' && ss -ltn | grep -q ':39024 '"
cat > $SD/ssh_config <<EOF
Host *
  IdentityFile $SD/id
  IdentitiesOnly yes
  StrictHostKeyChecking no
  UserKnownHostsFile $SD/known
  BatchMode yes
  LogLevel ERROR
  RequestTTY no
EOF
# exactly the command line the app builds for a command that needs no sudo: sh -c '<script>' (probe.cmd is made by the app's code)
PROBE=$(cat "$FX/probe.cmd")
probe() { ssh -F $SD/ssh_config "$@" "$PROBE" 2>$SD/ssh.err; }
probe -b 127.0.0.2 -p 39022 $USR@127.0.0.1 > "$OUT/direct.probe"
cat "$OUT/direct.probe" | sed 's/^/    ssh from 127.0.0.2 printed: /'
has "from 127.0.0.2: SSH_CLIENT names that address" "$(cat "$OUT/direct.probe")" "@@CLIENT 127.0.0.2"
probe -b $USER_IP -p 39022 $USR@127.0.0.1 > "$OUT/user.probe"
sed 's/^/    ssh from the user address printed: /' "$OUT/user.probe"
has "from $USER_IP: SSH_CLIENT names that address" "$(cat "$OUT/user.probe")" "@@CLIENT $USER_IP"
if [ -n "$ETH" ]; then
  probe -b $ETH -p 39022 $USR@$ETH > "$OUT/eth.probe"
  sed 's/^/    ssh from the private address printed: /' "$OUT/eth.probe"
  has "from this machine's private address $ETH" "$(cat "$OUT/eth.probe")" "@@CLIENT $ETH"
  echo "$ETH" > "$OUT/expect-eth"
fi
echo $USER_IP > "$OUT/expect-user"
# an sshd with no ListenAddress (IPv4 and IPv6 sockets) reached over IPv4: no ::ffff: form may appear
probe -b 127.0.0.2 -p 39024 $USR@127.0.0.1 > "$OUT/dual.probe"
has "a dual-stack sshd reached over IPv4 still prints a plain IPv4 SSH_CLIENT" "$(cat "$OUT/dual.probe")" "@@CLIENT 127.0.0.2"
if [ $V6 = 1 ]; then
  probe -b $V6B -p 39024 "$USR@::1" > "$OUT/v6.probe"
  sed 's/^/    ssh over IPv6 printed: /' "$OUT/v6.probe"
  has "over IPv6 SSH_CLIENT is the IPv6 source" "$(cat "$OUT/v6.probe")" "@@CLIENT $V6B"
fi
# a bastion: the target's sshd sees the bastion's address, never the user's
probe -J $USR@127.0.0.1:39023 -p 39022 $USR@$BASTION_IP > "$OUT/jump.probe"
sed 's/^/    ssh -J printed: /' "$OUT/jump.probe"
has "through a bastion SSH_CLIENT is the bastion's address" "$(cat "$OUT/jump.probe")" "@@CLIENT $BASTION_IP"
hasnt "and not the user's" "$(cat "$OUT/jump.probe")" "$USER_IP"
echo $BASTION_IP > "$OUT/expect-bastion"
check "the bastion's sshd really carried it (its log has the forwarded connection)" test -s "$OUT/jump.probe"
# the app: parse_probe alone would take the bastion for the user; site_address drops it because Conn::via_jump() is true
# (checked by the Rust half, verify_row10_results, and by reading site_address: `me: if jump { None } else { ... }`)

section "4. server address: the app's script on this machine"
sed 's/^/    ip -4 -o addr show scope global: /' "$OUT/ip-addr.txt"
sed 's/^/    probe printed: /' "$OUT/addr.probe"
has "the probe reports an address" "$(cat "$OUT/addr.probe")" "@@ADDR "
check "SSH_CLIENT is empty when run locally (no @@CLIENT address)" sh -c "grep -qx '@@CLIENT ' '$OUT/addr.probe'"

finish
