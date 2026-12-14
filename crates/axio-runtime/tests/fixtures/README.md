# Runtime test fixtures

## Test certificate authority

These files are synthetic fixtures for the loopback TLS tests in
`crates/axio-runtime`. They protect nothing. Never install or trust them
anywhere else. Each file starts with a label line before its PEM block,
which the tests skip.

| File | Contents |
| --- | --- |
| `ca.crt` | Self-signed root `CN=Axio synthetic test CA`, RSA 2048, SHA-256 |
| `ca-key.pkcs8` | The root's private key, kept only to issue a replacement server certificate |
| `server.crt` | Server certificate for `localhost` and `loopback.test`, issued by the root |
| `server-key.pkcs8` | The server certificate's private key |

The extensions avoid the root `.gitignore` patterns for keys and PEM files.

Both certificates are valid from 1 January 2019 to 1 December 2056. The
start date predates 1 July 2019 on purpose. macOS rejects a TLS server
certificate valid for more than 825 days if it was issued after that
date, even when it chains to a private root. Linux and Windows do not
apply that limit. RSA keys are used because the Windows TLS backend
imports PKCS#8 server keys only as RSA.

### Regenerating

Run in an empty temporary directory with OpenSSL 3.4 or later, which
supports `-not_before` and `-not_after`. Then copy the four files here
and add the label line to the top of each. OpenSSL skips the label
lines when it reads the files.

```sh
openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out ca-key.pkcs8
openssl req -x509 -new -key ca-key.pkcs8 -sha256 \
  -subj "/O=Axio test fixtures/CN=Axio synthetic test CA" \
  -not_before 20190101000000Z -not_after 20561201000000Z \
  -addext "basicConstraints=critical,CA:TRUE,pathlen:0" \
  -addext "keyUsage=critical,keyCertSign,cRLSign" \
  -addext "subjectKeyIdentifier=hash" \
  -out ca.crt

openssl genpkey -algorithm RSA -pkeyopt rsa_keygen_bits:2048 -out server-key.pkcs8
printf '%s\n' \
  "basicConstraints=critical,CA:FALSE" \
  "keyUsage=critical,digitalSignature,keyEncipherment" \
  "extendedKeyUsage=serverAuth" \
  "subjectAltName=DNS:localhost,DNS:loopback.test" \
  "subjectKeyIdentifier=hash" \
  "authorityKeyIdentifier=keyid" > server.ext
openssl req -new -key server-key.pkcs8 -subj "/O=Axio test fixtures/CN=localhost" |
  openssl x509 -req -CA ca.crt -CAkey ca-key.pkcs8 -sha256 -set_serial 2 \
    -not_before 20190101000000Z -not_after 20561201000000Z \
    -extfile server.ext -out server.crt
openssl verify -CAfile ca.crt server.crt
```

To issue a new server certificate from the existing root, run only the
second block with the checked-in `ca.crt` and `ca-key.pkcs8`.

## Ignore cases

`gitignore.txt` holds the cases that
`the_gitignore_cases_agree_with_git` in `src/files/walk/tests.rs` runs
through the file walker: a set of files and ignore files, and which
files a walk returns. Its header explains the format. Each case was
checked against Git, so the tests need no Git at run time. After
changing a case, check them all again with Git:

```sh
python3 -B gitignore.py
```

The script builds each case in a new repository in a temporary folder,
asks `git -c core.ignorecase=false check-ignore` about every listed
file, prints each disagreement and exits 1 if there is any.
