# Security policy

## Reporting a vulnerability

Please **do not** open a public GitHub issue for security problems.
Instead, use GitHub's private vulnerability reporting for this repository
(**Security → Advisories → Report a vulnerability**), or email the
maintainer. Please include steps to reproduce and the affected version
(commit or release).

You'll get an acknowledgement as soon as reasonably possible. Fixes are
released as commits on `main`; deployed instances should update by
rebuilding/redeploying (see the README's "Updating" notes).

## Hosting notes (operators)

- Serve OpenBerry over **HTTPS** in production and set `COOKIE_SECURE=1`
  (or terminate TLS at a proxy that sets `X-Forwarded-Proto: https`).
- Treat your Turso auth token and family invite codes as secrets; never
  commit them. Rotate a leaked Turso token with
  `turso db tokens create openberry`.
- Back up the local database file (`openberry.db`) or your Turso database.
- There is currently **no password reset, email verification, or account
  deletion** flow — anyone holding a family invite code can join that
  family. Only share invite codes with intended caregivers.

OpenBerry stores family tracking data (including children's birth dates
and health-adjacent logs) in whatever database you configure. You are
responsible for the security and backups of your deployment.
