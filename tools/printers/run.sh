#!/bin/sh
# SPDX-License-Identifier: AGPL-3.0-or-later
# Runs a command, or the relay's tests, next to what listens in printers that keep their own
# firmware: a real Moonraker, and Mosquitto and vsftpd set up as Bambu Lab's have them. And two
# made-up printers of Prusa's (prusa.py), one of them with eight tools, that look for the relay.
#   tools/printers/run.sh [command...]
# Needs mosquitto, vsftpd, openssl, python3-paho-mqtt, root for vsftpd (a user `bblp` is made), and
# Moonraker: MOONRAKER says how to start it (`pip install moonraker` has `moonraker`).
set -eu
here=$(cd "$(dirname "$0")" && pwd)
root=$(cd "$here/../.." && pwd)
certs=$root/home-safe/tools/test-certs
moonraker=${MOONRAKER:-moonraker}
serial=01P00A000000001
code=12345678
[ "$(id -u)" = 0 ] || sudo=sudo
PRINTERS=${PRINTERS:-$(mktemp -d)}
export PRINTERS
mkdir -p "$PRINTERS/bambu/card" "$PRINTERS/empty"
chmod 755 "$PRINTERS" "$PRINTERS/bambu" "$PRINTERS/empty"
pids=
stop() {
  for pid in $pids; do ${sudo:-} kill "$pid" 2> /dev/null || true; done
}
trap stop EXIT INT TERM

# Moonraker, and Klipper behind it: Snapmaker's U1, a printer with two heads, and one with a
# changer.
klipper() {
  dir=$PRINTERS/$1
  mkdir -p "$dir/gcodes" "$dir/config"
  cat > "$dir/config/moonraker.conf" <<END
[server]
host: 127.0.0.1
port: $2
klippy_uds_address: $dir/klippy.sock
[machine]
provider: none
validate_service: False
[authorization]
trusted_clients:
  127.0.0.0/8
END
  python3 "$here/klippy.py" "$dir/klippy.sock" "$dir/gcodes" "$3" > "$PRINTERS/klippy-$1.log" 2>&1 &
  pids="$pids $!"
  $moonraker -d "$dir" > "$PRINTERS/$1.log" 2>&1 &
  pids="$pids $!"
}
klipper moonraker 17125 u1
klipper heads 17126 heads
klipper changer 17127 changer

# From a place of their own: where they are installed, newer Ubuntus let them read only their
# usual files.
mkdir -p "$PRINTERS/bin"
for server in mosquitto mosquitto_passwd vsftpd; do
  cp "$(PATH=$PATH:/usr/sbin command -v $server)" "$PRINTERS/bin/$server"
done

# Mosquitto, which only takes the access code.
cp "$certs/maker-machine-chain.pem" "$PRINTERS/bambu/chain.pem"
cp "$certs/maker-machine-key.pem" "$PRINTERS/bambu/key.pem"
chmod 644 "$PRINTERS/bambu/key.pem"
rm -f "$PRINTERS/bambu/users"
"$PRINTERS/bin/mosquitto_passwd" -c -b "$PRINTERS/bambu/users" bblp "$code" 2> /dev/null
chmod 644 "$PRINTERS/bambu/users"
cat > "$PRINTERS/bambu/mosquitto.conf" <<END
listener 18883 127.0.0.1
certfile $PRINTERS/bambu/chain.pem
keyfile $PRINTERS/bambu/key.pem
tls_version tlsv1.2
listener 18884 127.0.0.1
allow_anonymous false
password_file $PRINTERS/bambu/users
END
"$PRINTERS/bin/mosquitto" -c "$PRINTERS/bambu/mosquitto.conf" > "$PRINTERS/mosquitto.log" 2>&1 &
pids="$pids $!"

# vsftpd: sealed from the first byte on, and the file's connection has to belong to the first.
id bblp > /dev/null 2>&1 || ${sudo:-} useradd -m -s /bin/bash bblp
echo "bblp:$code" | ${sudo:-} chpasswd
${sudo:-} chown bblp "$PRINTERS/bambu/card"
cat > "$PRINTERS/bambu/vsftpd.conf" <<END
listen=YES
listen_address=127.0.0.1
listen_port=10990
background=NO
anonymous_enable=NO
local_enable=YES
write_enable=YES
local_umask=022
chroot_local_user=YES
allow_writeable_chroot=YES
local_root=$PRINTERS/bambu/card
secure_chroot_dir=$PRINTERS/empty
pasv_min_port=15000
pasv_max_port=15100
seccomp_sandbox=NO
pam_service_name=vsftpd
ssl_enable=YES
implicit_ssl=YES
require_ssl_reuse=YES
strict_ssl_read_eof=YES
strict_ssl_write_shutdown=NO
ssl_tlsv12=YES
ssl_ciphers=ECDHE-RSA-AES256-GCM-SHA384:ECDHE-RSA-AES128-GCM-SHA256
rsa_cert_file=$PRINTERS/bambu/chain.pem
rsa_private_key_file=$PRINTERS/bambu/key.pem
END
${sudo:-} chown root "$PRINTERS/bambu/vsftpd.conf"
${sudo:-} "$PRINTERS/bin/vsftpd" "$PRINTERS/bambu/vsftpd.conf" > "$PRINTERS/vsftpd.log" 2>&1 &
pids="$pids $!"
sleep 1

# What is on their USB sticks. `connect.der` is its own authority, as the app makes it.
for one in "prusa 18080 1" "prusa-indx 18081 8"; do
  set -- $one "$@"
  folder=$PRINTERS/$1
  mkdir -p "$folder"
  openssl req -x509 -newkey ec -pkeyopt ec_paramgen_curve:prime256v1 -nodes -subj /CN=127.0.0.1 -days 3650 \
    -keyout "$folder/key.pem" -outform DER -out "$folder/connect.der" 2> /dev/null
  openssl ec -in "$folder/key.pem" -outform DER 2> /dev/null | dd bs=1 skip=7 count=32 of="$folder/key" 2> /dev/null
  cat > "$folder/prusa_printer_settings.ini" <<END
[service::connect]
hostname = 127.0.0.1
port = $2
tls = 1
custom_cert = 1
token = Tq7ZfB2xKm9LpR4sVw6Y
END
  python3 "$here/prusa.py" "$folder" "$folder/printed" "$3" > "$PRINTERS/$1.log" 2>&1 &
  pids="$pids $!"
  shift 3
done

python3 "$here/bambu.py" 127.0.0.1 18884 "$serial" "$code" "$PRINTERS/bambu/card" "$PRINTERS/bambu/printed" > "$PRINTERS/bambu.log" 2>&1 &
pids="$pids $!"

for _ in $(seq 60); do
  curl -s -f --noproxy 127.0.0.1 "http://127.0.0.1:17125/printer/info" "http://127.0.0.1:17126/printer/info" \
    "http://127.0.0.1:17127/printer/info" > /dev/null && break
  sleep 0.5
done
if [ $# = 0 ]; then
  set -- cargo test --manifest-path "$root/Cargo.toml" --locked -p hs-relay --test printers -- --ignored --test-threads 1
fi
"$@" || {
  tail -n 30 "$PRINTERS"/*.log
  exit 1
}
