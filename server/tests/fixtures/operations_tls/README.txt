Local-only TLS fixture for operations transport tests.
The private key is a public test fixture, never a deployment credential.
CA signs a localhost/127.0.0.1 server certificate for 10 years from 2026-10-04.
Clients still verify both chain and hostname. No product trust-root override.
