#!/bin/bash
# Row 11: HTTPS with a REAL certbot against a REAL ACME server (Pebble, Let's Encrypt's own test CA) on a real nginx and
# Apache, on a Debian-family host with systemd (a WSL2 Ubuntu works). It is NOT a test of Let's Encrypt production.
#
#   wsl-row11.sh up      start Pebble, move nginx and Apache to ports 38080/38443, write /tmp/ep-test-pebble/env
#   wsl-row11.sh down    undo everything `up` did and print the verdict lines wsl-all.sh looks for
#   wsl-row11.sh         up, the Rust test (needs cargo here, as root), down
#
# From Windows use `wsl-all.sh row11`: it runs `up` and `down` in WSL and the Rust test on the host (which reaches the
# distribution through wsl.exe). The Rust test (src-tauri/src/manage/certbot_live.rs) drives the text EdgePane generates
# (site configs, certbot request/renew/delete/auto-renew/scan scripts) and EdgePane's own parsers on what certbot wrote.
#
# Needs: certbot python3-certbot-nginx python3-certbot-apache pebble nginx apache2 curl openssl, and public DNS for
# *.127-0-0-1.sslip.io (a name that resolves to 127.0.0.1) so Pebble's validation resolves the names for real.
# Everything it makes is named ep-test* / ep-cert*; it uses only ports 14000, 15000, 38080 and 38443.
ROW=row11
T=/tmp/ep-test-pebble
ST=$T/state
HTTP=38080
TLS=38443
[ "$(id -u)" = 0 ] || { echo "run as root" >&2; exit 2; }
PASS=0; FAIL=0
ok() { PASS=$((PASS+1)); printf '  PASS  %s\n' "$*"; }
bad() { FAIL=$((FAIL+1)); printf '  FAIL  %s\n' "$*"; }
need() { command -v "$1" >/dev/null 2>&1 || { echo "missing: $1 (apt install certbot python3-certbot-nginx python3-certbot-apache pebble nginx apache2 curl)" >&2; exit 2; }; }

up() {
  for c in certbot pebble nginx apache2ctl curl openssl; do need $c; done
  [ "$(ps -p 1 -o comm= 2>/dev/null)" = systemd ] || { echo "systemd must be PID 1" >&2; exit 2; }
  [ ! -e $T/pebble.pid ] || { echo "$T already exists: run '$0 down' first" >&2; exit 2; }
  for u in nginx apache2; do
    systemctl is-active -q $u && { echo "$u is running: this row needs the system $u to itself" >&2; exit 2; }
  done
  for p in 14000 15000 $HTTP $TLS; do
    ss -ltn | grep -q ":$p " && { echo "port $p is in use" >&2; exit 2; }
  done
  getent hosts ep-cert.127-0-0-1.sslip.io | grep -q '^127\.0\.0\.1' || { echo "ep-cert.127-0-0-1.sslip.io does not resolve to 127.0.0.1 (public DNS needed)" >&2; exit 2; }
  mkdir -p $T/ca $ST && cd $T/ca || exit 2
  # what certbot already had before this row (certbot adds its own option files and an account)
  for f in options-ssl-nginx.conf options-ssl-apache.conf ssl-dhparams.pem; do [ -e /etc/letsencrypt/$f ] && touch $ST/had-$f; done
  # Pebble keeps its accounts in memory: one a previous run left (the 127.0.0.1:14000 server) would be "not found"
  rm -rf /etc/letsencrypt/accounts/127.0.0.1*
  ls -d /etc/letsencrypt/accounts/* 2>/dev/null > $ST/accounts-before
  # a throwaway CA and a server certificate for Pebble's own HTTPS listener (the package ships no test certificates)
  openssl req -x509 -newkey rsa:2048 -nodes -days 2 -keyout ca.key -out ca.pem -subj "/CN=ep-test minica" 2>/dev/null
  openssl req -newkey rsa:2048 -nodes -keyout key.pem -out csr.pem -subj "/CN=pebble" 2>/dev/null
  printf 'subjectAltName=IP:127.0.0.1,DNS:localhost\n' > ext
  openssl x509 -req -in csr.pem -CA ca.pem -CAkey ca.key -CAcreateserial -days 2 -extfile ext -out cert.pem 2>/dev/null || exit 2
  # Pebble checks http-01 on `httpPort`: the port nginx and Apache listen on, because the web server plugins answer the
  # challenge themselves (certbot is told the same port with --http-01-port)
  cat > $T/pebble.json <<J
{"pebble":{"listenAddress":"127.0.0.1:14000","managementListenAddress":"127.0.0.1:15000","certificate":"$T/ca/cert.pem","privateKey":"$T/ca/key.pem","httpPort":$HTTP,"tlsPort":5001,"ocspResponderURL":"","externalAccountBindingRequired":false}}
J
  PEBBLE_VA_NOSLEEP=1 PEBBLE_WFE_NONCEREJECT=0 setsid pebble -config $T/pebble.json > $T/pebble.log 2>&1 < /dev/null &
  echo $! > $T/pebble.pid
  local i; for i in 1 2 3 4 5 6 7 8 9 10; do curl -fsS --cacert $T/ca/ca.pem https://127.0.0.1:14000/dir >/dev/null 2>&1 && break; sleep 1; done
  curl -fsS --cacert $T/ca/ca.pem https://127.0.0.1:14000/dir >/dev/null || { echo "pebble did not start"; cat $T/pebble.log; down >/dev/null; exit 2; }
  # the certificates Pebble issues chain to its own root (new at every start), served by its management port
  curl -fsS --cacert $T/ca/ca.pem https://127.0.0.1:15000/roots/0 > $T/root.pem || exit 2
  cat > $T/env <<E
export PEB_ACME=https://127.0.0.1:14000/dir
export PEB_ROOT=$T/root.pem
export EP_HTTP=$HTTP
export EP_TLS=$TLS
export REQUESTS_CA_BUNDLE=$T/ca/ca.pem
E
  # the web servers listen on high ports; the distribution's default sites and Listen lines are put aside
  mkdir -p $T/aside
  [ -L /etc/nginx/sites-enabled/default ] && mv /etc/nginx/sites-enabled/default $T/aside/nginx-default && touch $ST/aside-nginx
  [ -L /etc/apache2/sites-enabled/000-default.conf ] && mv /etc/apache2/sites-enabled/000-default.conf $T/aside/apache-default && touch $ST/aside-apache
  if [ -f /etc/apache2/ports.conf ]; then
    cp -p /etc/apache2/ports.conf $T/aside/ports.conf
    sed -E "s/^([[:space:]]*Listen[[:space:]]+)80\$/\1$HTTP/; s/^([[:space:]]*Listen[[:space:]]+)443\$/\1$TLS/" $T/aside/ports.conf > /etc/apache2/ports.conf
  fi
  # certbot-apache ignores --https-port: it always writes `<VirtualHost *:443>` and `Listen 443`. Under WSL with mirrored
  # networking 443 belongs to Windows, so Apache could not start. This stand-in for apache2ctl (passed with --apache-ctl)
  # moves exactly those two things to the high port before Apache reads them, then runs the real apache2ctl.
  mkdir -p $T/shim
  ls /etc/apache2/mods-enabled > $ST/mods-before 2>/dev/null
  cat > $T/shim/apache2ctl <<S
#!/bin/sh
sed -i '/^<IfModule mod_ssl.c>\$/,/^<\/IfModule>\$/d' /etc/apache2/ports.conf
for f in /etc/apache2/sites-available/ep-test-cb-*-le-ssl.conf; do [ -f "\$f" ] && sed -i 's/:443>/:$TLS>/' "\$f"; done
exec $(command -v apache2ctl) "\$@"
S
  chmod +x $T/shim/apache2ctl
  echo "export EP_APACHECTL=$T/shim/apache2ctl" >> $T/env
  echo "up: pebble pid $(cat $T/pebble.pid), http-01 on $HTTP, https on $TLS"
}

down() {
  local left=0 aside_n aside_a
  [ -e $ST/aside-nginx ] && aside_n=1
  [ -e $ST/aside-apache ] && aside_a=1
  [ -f $T/pebble.pid ] && kill "$(cat $T/pebble.pid)" 2>/dev/null
  # only these two services, and only because `up` found them stopped
  if [ -d $T ]; then
    systemctl stop nginx apache2 >/dev/null 2>&1
    for h in $(ls /etc/letsencrypt/live 2>/dev/null | grep '^ep-cert'); do certbot delete --non-interactive --cert-name "$h" >/dev/null 2>&1; done
    rm -f /etc/nginx/sites-enabled/ep-test-cb* /etc/nginx/sites-available/ep-test-cb* /etc/apache2/sites-enabled/ep-test-cb* /etc/apache2/sites-available/ep-test-cb*
    rm -rf /var/www/edgepane/ep-test-cb*
    for a in /etc/nginx/.edgepane-site-* /etc/apache2/.edgepane-site-*; do [ -d "$a" ] && grep -q ep-test-cb "$a/original" 2>/dev/null && rm -rf "$a"; done
    rm -f /etc/cron.d/certbot-renew.ep-test-aside
    # Apache modules certbot's plugin switched on (ssl, socache_shmcb, rewrite...)
    for m in /etc/apache2/mods-enabled/*; do [ -e "$m" ] || [ -L "$m" ] || continue; grep -qx "$(basename "$m")" $ST/mods-before 2>/dev/null || rm -f "$m"; done
    # -L, not -e: Apache's link is relative and dangles once it is moved aside
    [ -L $T/aside/nginx-default ] && mv $T/aside/nginx-default /etc/nginx/sites-enabled/default
    [ -L $T/aside/apache-default ] && mv $T/aside/apache-default /etc/apache2/sites-enabled/000-default.conf
    [ -f $T/aside/ports.conf ] && cp -p $T/aside/ports.conf /etc/apache2/ports.conf
    # the Pebble account certbot registered, and the option files certbot wrote that were not there before
    for d in /etc/letsencrypt/accounts/*; do [ -d "$d" ] && ! grep -qx "$d" $ST/accounts-before 2>/dev/null && rm -rf "$d"; done
    for f in options-ssl-nginx.conf options-ssl-apache.conf ssl-dhparams.pem; do [ -e $ST/had-$f ] || rm -f /etc/letsencrypt/$f; done
    rm -rf $T
  fi
  for p in 14000 15000 $HTTP $TLS; do ss -ltn | grep -q ":$p " && { echo "port $p is still in use"; left=$((left+1)); }; done
  [ -e $T ] && left=$((left+1))
  ls /etc/letsencrypt/live 2>/dev/null | grep -q '^ep-cert' && left=$((left+1))
  ls /etc/nginx/sites-available/ep-test* /etc/apache2/sites-available/ep-test-cb* 2>/dev/null | grep -q . && left=$((left+1))
  [ -z "$aside_n" ] || [ -L /etc/nginx/sites-enabled/default ] || left=$((left+1))
  [ -z "$aside_a" ] || [ -L /etc/apache2/sites-enabled/000-default.conf ] || left=$((left+1))
  echo "accounts and state folders left over: $left"
}

case "${1:-all}" in
  up) up ;;
  down) down ;;
  all)
    here=$(cd "$(dirname "$0")" && pwd)
    command -v cargo >/dev/null || { echo "cargo is not installed here: run the row from Windows with wsl-all.sh row11" >&2; exit 2; }
    up || exit 2
    ( cd "$here/../../src-tauri" && EDGEPANE_TEST_CERTBOT_LIVE=1 cargo test --locked --bin edgepane certbot_live -- --ignored --test-threads=1 --nocapture ) 2>&1 | tr -d '\r' | tee $T/cargo.log
    if grep -q '^test result: ok. 2 passed; 0 failed' $T/cargo.log; then ok "both real certbot tests passed (nginx and Apache)"; else bad "the Rust test did not pass"; fi
    printf '\n%s: %d passed, %d failed\n' "$ROW" "$PASS" "$FAIL"
    down
    [ "$FAIL" -eq 0 ] ;;
  *) echo "usage: $0 [up|down]" >&2; exit 2 ;;
esac
