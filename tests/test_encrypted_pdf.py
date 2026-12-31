#!/usr/bin/env python3
"""Encrypted PDF handling: decrypt empty-user-password PDFs, reject password-protected ones."""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
CLI = ROOT / "target" / "release" / ("pdfdecomp.exe" if os.name == "nt" else "pdfdecomp")
QPDF = Path(os.environ.get("QPDF") or shutil.which("qpdf") or r"C:\Program Files\qpdf\bin\qpdf.exe")


def run_cli(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(CLI), *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
    )


def run_qpdf(*args: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [str(QPDF), *args],
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=120,
    )


def main() -> int:
    if not CLI.is_file():
        print(f"missing CLI: {CLI}", file=sys.stderr)
        return 1
    if not QPDF.is_file():
        print(f"missing qpdf: {QPDF}", file=sys.stderr)
        return 1
    try:
        import pymupdf
    except Exception as exc:
        print(f"missing PyMuPDF: {exc}", file=sys.stderr)
        return 1

    checks: dict[str, bool] = {}
    details: dict[str, object] = {}
    with tempfile.TemporaryDirectory() as tmp:
        tmp_path = Path(tmp)
        plain = tmp_path / "plain.pdf"
        shutil.copyfile(ROOT / "tests" / "fixtures" / "paper_01.pdf", plain)

        enc_empty = tmp_path / "enc_empty.pdf"
        encrypt_empty = run_qpdf("--encrypt", "", "owner", "256", "--", str(plain), str(enc_empty))
        checks["qpdf_encrypt_empty"] = encrypt_empty.returncode == 0 and enc_empty.is_file()
        if not checks["qpdf_encrypt_empty"]:
            print("qpdf encrypt failed", encrypt_empty.stderr[:400])
            return 1

        inspected = run_cli("inspect", str(enc_empty), "--blocks")
        checks["empty_user_inspect_ok"] = inspected.returncode == 0
        data = json.loads(inspected.stdout) if inspected.returncode == 0 else {}
        summary = data.get("summary", {})
        checks["empty_user_was_encrypted"] = summary.get("was_encrypted") is True
        checks["empty_user_pages"] = summary.get("page_count") == 1
        blocks = [b for b in data.get("blocks", []) if b.get("is_editable")]
        checks["empty_user_has_editable_block"] = bool(blocks)
        details["empty_user"] = {"summary": summary, "editable": len(blocks)}
        if not blocks:
            print(json.dumps({"ok": False, "checks": checks, "details": details}, ensure_ascii=False, indent=2))
            return 1

        block = blocks[0]
        out = tmp_path / "enc_empty_edited.pdf"
        replacement = "加密文档编辑测试：龘靐齉爩䶮。"
        replaced = run_cli("replace", str(enc_empty), str(block["block_id"]), replacement, "--out", str(out))
        checks["empty_user_replace_ok"] = replaced.returncode == 0 and out.is_file()
        if checks["empty_user_replace_ok"]:
            qpdf_check = run_qpdf("--check", str(out))
            checks["edited_qpdf_check"] = qpdf_check.returncode == 0
            encryption = run_qpdf("--show-encryption", str(out))
            checks["edited_is_unencrypted"] = "File is not encrypted" in (encryption.stdout + encryption.stderr)
            doc = pymupdf.open(out)
            checks["edited_text_matches"] = replacement in doc[0].get_text()
            checks["edited_opens_without_password"] = not doc.needs_pass and not doc.is_encrypted
            doc.close()
        else:
            details["replace_error"] = replaced.stderr[:400]

        enc_rc4 = tmp_path / "enc_rc4.pdf"
        encrypt_rc4 = run_qpdf("--allow-weak-crypto", "--encrypt", "", "owner", "128", "--", str(plain), str(enc_rc4))
        checks["qpdf_encrypt_rc4"] = encrypt_rc4.returncode == 0 and enc_rc4.is_file()
        if checks["qpdf_encrypt_rc4"]:
            rc4_inspect = run_cli("inspect", str(enc_rc4), "--blocks")
            rc4_summary = json.loads(rc4_inspect.stdout).get("summary", {}) if rc4_inspect.returncode == 0 else {}
            checks["rc4_empty_user_opens"] = rc4_inspect.returncode == 0 and rc4_summary.get("was_encrypted") is True
            details["rc4"] = rc4_summary
            if rc4_inspect.returncode != 0:
                details["rc4_error"] = (rc4_inspect.stderr or rc4_inspect.stdout).strip()[:300]
        else:
            details["rc4_error"] = encrypt_rc4.stderr[:400]

        enc_user = tmp_path / "enc_user.pdf"
        encrypt_user = run_qpdf("--encrypt", "secret", "owner", "256", "--", str(plain), str(enc_user))
        checks["qpdf_encrypt_user"] = encrypt_user.returncode == 0 and enc_user.is_file()
        if checks["qpdf_encrypt_user"]:
            user_inspect = run_cli("inspect", str(enc_user))
            user_output = (user_inspect.stdout + user_inspect.stderr).lower()
            checks["user_password_rejected"] = user_inspect.returncode != 0 and "encrypted" in user_output
            details["user_password_error"] = (user_inspect.stderr or user_inspect.stdout).strip()[:240]

        direct = tmp_path / "enc_direct_dict.pdf"
        mupdf_doc = pymupdf.open()
        page = mupdf_doc.new_page()
        page.insert_text((72, 72), "Direct encryption dictionary")
        mupdf_doc.save(
            str(direct),
            encryption=pymupdf.PDF_ENCRYPT_AES_256,
            owner_pw="owner",
            user_pw="",
        )
        mupdf_doc.close()
        direct_inspect = run_cli("inspect", str(direct))
        direct_output = (direct_inspect.stdout + direct_inspect.stderr).lower()
        checks["direct_encrypt_dict_rejected"] = direct_inspect.returncode != 0 and "encrypted" in direct_output
        details["direct_dict_error"] = (direct_inspect.stderr or direct_inspect.stdout).strip()[:240]

    ok = all(checks.values())
    print(json.dumps({"ok": ok, "checks": checks, "details": details}, ensure_ascii=False, indent=2))
    return 0 if ok else 1


if __name__ == "__main__":
    sys.exit(main())
