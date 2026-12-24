#!/bin/sh
set -eu
cd "$(dirname "$0")"
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT

raw_point() {
  openssl ec -in "$1" -pubout -outform DER 2>/dev/null | tail -c 65 | xxd -p | tr -d '\n'
}

raw_signature() {
  openssl asn1parse -inform DER -in "$1" | awk -F: '/INTEGER/ {print $NF}' | while read -r n; do
    n=$(printf '%s' "$n" | tr 'A-F' 'a-f')
    while [ ${#n} -gt 64 ]; do n=${n#??}; done
    while [ ${#n} -lt 64 ]; do n="0$n"; done
    printf '%s' "$n"
  done
}

sign() {
  printf '%s' "$2" > "$work/msg"
  openssl dgst -sha256 -sign "$1" -out "$work/sig.der" "$work/msg"
  raw_signature "$work/sig.der"
}

hex() {
  printf '%s' "$1" | xxd -p | tr -d '\n'
}

openssl ecparam -name prime256v1 -genkey -noout -out "$work/a.pem"
openssl ecparam -name prime256v1 -genkey -noout -out "$work/b.pem"
a=$(raw_point "$work/a.pem")
b=$(raw_point "$work/b.pem")

m1='orbweave-update-v1
{"schema":1}'
m2='orbweave-update-v1
{"build":42,"channel":"stable"}'
m3='x'
s1=$(sign "$work/a.pem" "$m1")
s2=$(sign "$work/a.pem" "$m2")
s3=$(sign "$work/b.pem" "$m3")
swapped=$(printf '%s' "$s1" | cut -c65-128)$(printf '%s' "$s1" | cut -c1-64)

{
  echo "valid $a $(hex "$m1") $s1"
  echo "valid $a $(hex "$m2") $s2"
  echo "valid $b $(hex "$m3") $s3"
  echo "invalid $a $(hex "$m2") $s1"
  echo "invalid $b $(hex "$m1") $s1"
  echo "invalid $a $(hex "$m1") $swapped"
  echo "invalid $a $(hex "$m3") $s3"
} > vectors.txt
