#!/bin/bash
# Makes the test messages with OpenSSL and GnuPG. The private keys are
# thrown away; the certificates and keys last until 2126.
set -euo pipefail
cd "$(dirname "$0")"
W=$(mktemp -d); trap 'gpgconf --homedir "$W/g" --kill all; rm -rf "$W"' EXIT
rm -f ./*.eml ./*.pem ./*.asc
o() { openssl "$@" 2>/dev/null; }
printf 'Content-Type: text/plain; charset=utf-8\r\n\r\nCiao, il bonifico di 100 euro \xc3\xa8 partito.\r\nAnna\r\n' > "$W/text"
head() { printf 'From: Anna <%s>\r\nTo: me@example.com\r\nSubject: Bonifico\r\nDate: Thu, 24 Dec 2026 10:00:00 +0000\r\nMessage-ID: <%s@test>\r\nMIME-Version: 1.0\r\n' "$1" "$2"; }

# S/MIME: an authority, a middle one, and certificates.
o req -x509 -newkey rsa:2048 -nodes -keyout "$W/ca.key" -out ca.pem -days 36500 -subj "/O=Test Authority/CN=Test Root" \
  -addext basicConstraints=critical,CA:TRUE -addext keyUsage=critical,keyCertSign
o req -newkey rsa:2048 -nodes -keyout "$W/mid.key" -out "$W/mid.csr" -subj "/O=Test Middle/CN=Test Middle CA"
o x509 -req -in "$W/mid.csr" -CA ca.pem -CAkey "$W/ca.key" -set_serial 2 -days 36500 -out "$W/mid.pem" \
  -extfile <(printf 'basicConstraints=critical,CA:TRUE\nkeyUsage=critical,keyCertSign')
cert() { # name, key options, days, purpose
  o req $2 -nodes -keyout "$W/$1.key" -out "$W/$1.csr" -subj "/CN=Anna Rossi"
  o x509 -req -in "$W/$1.csr" -CA "$W/mid.pem" -CAkey "$W/mid.key" -set_serial $RANDOM -days "$3" -out "$W/$1.pem" \
    -extfile <(printf 'subjectAltName=email:Anna@example.com\nkeyUsage=critical,digitalSignature\nextendedKeyUsage=%s\nsubjectKeyIdentifier=hash' "$4")
}
cert rsa "-newkey rsa:2048" 36500 emailProtection
cert ec "-newkey ec -pkeyopt ec_paramgen_curve:P-256" 36500 emailProtection
cert web "-newkey rsa:2048" 36500 serverAuth
cert short "-newkey rsa:2048" 1 emailProtection
o req -x509 -newkey rsa:2048 -nodes -keyout "$W/self.key" -out "$W/self.pem" -days 36500 -subj "/CN=Anna Rossi/emailAddress=anna@example.com"
smime() { # file, from, certificate, options
  { head "$2" "$1"; o cms -sign -binary -in "$W/text" -signer "$W/$3.pem" -inkey "$W/$3.key" -certfile "$W/mid.pem" "${@:4}" | sed '/^MIME-Version/d' | sed 's/\r$//; s/$/\r/'; } > "smime-$1.eml"
}
smime rsa anna@example.com rsa -md sha256
smime pss anna@example.com rsa -md sha256 -keyopt rsa_padding_mode:pss -keyopt rsa_pss_saltlen:-1
smime ec anna@example.com ec -md sha384 -keyid
smime noattr anna@example.com rsa -md sha512 -noattr
smime sha1 anna@example.com rsa -md sha1
smime inside anna@example.com rsa -md sha256 -nodetach
smime insidestream anna@example.com rsa -md sha256 -nodetach -stream
smime other mallory@example.com rsa -md sha256
smime self anna@example.com self -md sha256
smime web anna@example.com web -md sha256
smime short anna@example.com short -md sha256
{ head anna@example.com encrypted; o cms -encrypt -in "$W/text" -aes256 "$W/rsa.pem" | sed '/^MIME-Version/d'; } > smime-encrypted.eml

# OpenPGP: a key that signs itself, one with a signing subkey.
mkdir -m 700 "$W/g"
g() { gpg --homedir "$W/g" --batch --quiet --no-tty --pinentry-mode loopback --passphrase '' "$@" 2>/dev/null; }
g --quick-gen-key "Anna Rossi <anna@example.com>" ed25519 sign never
g --quick-gen-key "Bruno <bruno@example.com>" rsa2048 cert never
B=$(g --list-keys --with-colons bruno@example.com | awk -F: '/^fpr/{print $10; exit}')
g --quick-add-key "$B" rsa2048 sign never
g --armor --export anna@example.com > anna.asc
g --armor --export bruno@example.com > bruno.asc
pgp() { # file, from, key, options
  g --armor --detach-sign -u "$3" "${@:4}" -o "$W/sig" "$W/text"
  { head "$2" "$1"; printf 'Content-Type: multipart/signed; micalg=pgp-sha512; protocol="application/pgp-signature"; boundary="b1"\r\n\r\n--b1\r\n'
    cat "$W/text"; printf '\r\n--b1\r\nContent-Type: application/pgp-signature; name="signature.asc"\r\n\r\n'
    sed 's/$/\r/' "$W/sig"; printf '\r\n--b1--\r\n'; } > "pgp-$1.eml"; rm "$W/sig"
}
pgp anna anna@example.com anna@example.com
pgp bruno bruno@example.com bruno@example.com
pgp text anna@example.com anna@example.com --textmode
pgp sha1 bruno@example.com bruno@example.com --digest-algo SHA1 --allow-weak-digest-algos
pgp other mallory@example.com anna@example.com
A=$(g --list-keys --with-colons anna@example.com | awk -F: '/^fpr/{print $10; exit}')
sed 's/^:---/---/' "$W/g/openpgp-revocs.d/$A.rev" | g --import
g --armor --export anna@example.com > anna-revoked.asc
