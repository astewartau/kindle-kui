#!/bin/sh
cp -f /mnt/us/apps/kui/run-kui.sh /var/tmp/run-kui.sh
chmod +x /var/tmp/run-kui.sh
nohup /bin/sh /var/tmp/run-kui.sh </dev/null >/dev/null 2>&1 &
