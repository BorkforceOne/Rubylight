#!/bin/sh
# Starts the web server. nginx has to be told the name servers, and every network gives its containers other ones.
# /dev/shm is memory that every container may write to, even when everything else is read-only.
set -eu
umask 022
mkdir -p /dev/shm/site/data
servers=$(awk '$1 == "nameserver" && $2 !~ /%/ { print index($2, ":") ? "[" $2 "]" : $2 }' /etc/resolv.conf | tr '\n' ' ')
echo "resolver ${servers:-127.0.0.11} ipv6=off;" > /dev/shm/site/resolver.conf
exec nginx -e stderr -c /etc/site/nginx.conf
