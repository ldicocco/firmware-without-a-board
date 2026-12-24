# Test certificates (Chapter 19)

These files are test material, published on purpose. `lab-certs`
(`cargo run -p lab-certs` in `code/host`) made them:

- `lab-ca.pem` / `.der`: the lab's own certificate authority, which the Lab Monitor's
  firmware carries and trusts.
- `localhost.pem` and `localhost-key.pem` (and `.der`): a certificate for `localhost`
  that the lab CA signs, used by `lab-server` and the host tests.
- `impostor.pem` and `impostor-key.pem` (and `.der`): a certificate for the same name,
  signed by another CA, which the firmware must refuse.

The private keys are public: anyone can read them here. Never trust this CA, or use
these keys, anywhere but the book's tests.
