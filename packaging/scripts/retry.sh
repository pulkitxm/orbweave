#!/bin/sh
for wait in 10 30 60 120; do
  "$@" && exit 0
  echo "retry: \"$1\" failed, trying again in $wait s" >&2
  sleep "$wait"
done
exec "$@"
