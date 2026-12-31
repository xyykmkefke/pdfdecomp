# Security Policy

## Supported versions

Only the latest `main` branch and tagged releases are supported with security fixes.

## Reporting a vulnerability

Please do not open a public issue for security-sensitive reports. Use GitHub's
[private vulnerability reporting](https://github.com/xyykmkefke/pdfdecomp/security/advisories/new)
and include:

- affected version or commit;
- reproduction steps or a minimal PDF/input if safe to share;
- expected and observed impact.

We will acknowledge valid reports and coordinate a fix and disclosure timeline.
Do not include real credentials, private PDFs, or personal data in reports.

## Scope notes

- PdfDecomp parses untrusted PDF files locally; parser hardening and malformed-input
  handling are in scope.
- The local bridge uses a token query parameter for localhost development; do not
  expose it to untrusted networks.
- The optional ONNX model is downloaded separately and is not part of the repository.
- Accepted dependency advisories: `cargo audit` currently ignores `RUSTSEC-2024-0436` (`paste` via wgpu 22 → metal, macOS-only) and `RUSTSEC-2026-0192` (`ttf-parser` direct/fontdue font metrics); both are unmaintained warnings with no fixed release. See `.cargo/audit.toml`; remove the ignores when upstream releases replacements.
