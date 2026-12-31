# Security Policy

## Reporting a vulnerability

Report vulnerabilities privately through the "Report a vulnerability" button on
the repository's Security tab (GitHub private vulnerability reporting). Do not
open a public issue for a suspected vulnerability.

Include the affected version or commit, the steps to reproduce, and the impact
you observed. Use synthetic data in reproductions. Never attach a real world
database, journal export, token or log that contains private information.

## Trust boundary

Ekifo is local-first. The planned `ekifo serve` command is designed for use on
one machine by its owner:

- It binds to `127.0.0.1` on an ephemeral port only. It is not built to be
  exposed to a LAN or the internet, and putting it behind a proxy or tunnel is
  unsupported.
- It checks `Host` and `Origin` exactly, sends no permissive CORS headers,
  requires a bearer token and serves a strict Content Security Policy.
- A process running as the same operating system user can read the world
  database file and is outside the boundary that Ekifo can defend.
- World database files are not encrypted by Ekifo. Use full disk encryption if
  you need protection at rest.

The full design is in
[ADR-005](docs/decisions/ADR-005-tablet-ui-transport-and-security.md).

## Supported versions

The project is pre-release. Only the latest commit on `main` receives fixes.
