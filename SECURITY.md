# Security Policy

## Supported versions

Security fixes are made for the latest released version.

## Reporting a vulnerability

**Please don't open a public issue for security problems.** Report them privately with
[GitHub's private vulnerability reporting](https://github.com/nberryman/gecko-backup-consolidator/security/advisories/new).

Please include the affected version, your OS, steps to reproduce, and the impact you
expect. You should get an acknowledgement within a few days. We'll agree on a disclosure
timeline with you and credit you in the release notes if you'd like.

## Scope and design notes

Things we especially want to hear about:

- any way Gecko could modify or delete files on a source, or overwrite or delete files on
  a master
- path traversal through crafted file or folder names
- weaknesses in the encryption feature: AES-256 zip (WinZip AE-2) with a PBKDF2-HMAC-SHA256
  verifier at 600,000 iterations. The passphrase is never written to disk.
- script injection in the UI through file names or metadata
- anything that leaks data over the network. The only network request is the opt-in
  update check to `api.github.com`, which is also the only host the CSP allows.

Not in scope: attacks that need an attacker to already control your user account or the
master drive's contents.

## Secrets in this repository

This project needs no API keys or secrets to build or run. Release code-signing material
(if used) is stored only as encrypted GitHub Actions secrets and is never committed.
