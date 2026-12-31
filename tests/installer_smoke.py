#!/usr/bin/env python3
"""Silent install, deep-link launch, and uninstall smoke test for the Windows NSIS installer.

Windows-only. Requires a clean install location (no existing %LOCALAPPDATA%\\PdfDecomp,
shortcuts, or uninstall registry key). An existing pdfdecomp:// protocol registration is
backed up and restored so development builds keep their handler.
"""
from __future__ import annotations

import argparse
import json
import os
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
_INSTALLERS = sorted((ROOT / "release").glob("PdfDecomp_*_x64-setup.exe"))
DEFAULT_INSTALLER = _INSTALLERS[-1] if _INSTALLERS else ROOT / "release" / "PdfDecomp_0.1.4_x64-setup.exe"
APP_NAME = "PdfDecomp"
BINARY_NAME = "pdfdecomp-desktop.exe"
PROTOCOL_KEY = r"Software\Classes\pdfdecomp"
REG_PROTOCOL_KEY = r"HKCU\Software\Classes\pdfdecomp"
PROTOCOL_COMMAND_KEY = PROTOCOL_KEY + r"\shell\open\command"
UNINSTALL_KEY = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\PdfDecomp"
SMOKE_URI = "pdfdecomp://open?source=installer-smoke"


def run(cmd: list[str], *, timeout: int = 120, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run(
        cmd,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
        timeout=timeout,
        env=env,
    )


def key_exists(path: str) -> bool:
    import winreg

    try:
        winreg.OpenKey(winreg.HKEY_CURRENT_USER, path).Close()
        return True
    except OSError:
        return False


def reg_default(path: str) -> str:
    import winreg

    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path) as key:
        return str(winreg.QueryValueEx(key, "")[0])


def reg_value(path: str, name: str) -> str:
    import winreg

    with winreg.OpenKey(winreg.HKEY_CURRENT_USER, path) as key:
        return str(winreg.QueryValueEx(key, name)[0])


def wait_until(predicate, timeout: float, interval: float = 0.5) -> bool:
    deadline = time.monotonic() + timeout
    while time.monotonic() < deadline:
        if predicate():
            return True
        time.sleep(interval)
    return bool(predicate())


def shortcut_target(path: Path) -> str:
    env = {**os.environ, "LNK_PATH": str(path)}
    script = "$s=(New-Object -ComObject WScript.Shell).CreateShortcut($env:LNK_PATH); Write-Output $s.TargetPath"
    result = run(["powershell", "-NoProfile", "-Command", script], timeout=30, env=env)
    return result.stdout.strip()


def find_installed_process(exe_path: Path) -> tuple[int, str] | None:
    env = {**os.environ, "EXE_PATH": str(exe_path)}
    script = (
        "$p = Get-Process pdfdecomp-desktop -ErrorAction SilentlyContinue | "
        "Where-Object { $_.Path -and ($_.Path -ieq $env:EXE_PATH) } | Select-Object -First 1; "
        "if ($null -ne $p) { Write-Output ($p.Id.ToString() + '|' + $p.MainWindowTitle) }"
    )
    result = run(["powershell", "-NoProfile", "-Command", script], timeout=30, env=env)
    line = result.stdout.strip().splitlines()[0] if result.stdout.strip() else ""
    if "|" not in line:
        return None
    pid, title = line.split("|", 1)
    try:
        return int(pid), title
    except ValueError:
        return None


def stop_process(pid: int) -> None:
    env = {**os.environ, "PDFDECOMP_PID": str(pid)}
    run(
        ["powershell", "-NoProfile", "-Command", "Stop-Process -Id $env:PDFDECOMP_PID -Force -ErrorAction SilentlyContinue"],
        timeout=30,
        env=env,
    )


def same_path(left: str, right: Path) -> bool:
    return os.path.normcase(os.path.abspath(left)) == os.path.normcase(os.path.abspath(str(right)))


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--installer", type=Path, default=DEFAULT_INSTALLER)
    args = parser.parse_args()

    if os.name != "nt":
        print(json.dumps({"skipped": True, "reason": "Windows-only installer smoke"}, ensure_ascii=False, indent=2))
        return 0

    installer = args.installer.resolve()
    install_dir = Path(os.environ["LOCALAPPDATA"]) / APP_NAME
    exe_path = install_dir / BINARY_NAME
    uninstaller = install_dir / "uninstall.exe"
    desktop_lnk = Path(os.environ["USERPROFILE"]) / "Desktop" / f"{APP_NAME}.lnk"
    start_lnk = Path(os.environ["APPDATA"]) / "Microsoft" / "Windows" / "Start Menu" / "Programs" / f"{APP_NAME}.lnk"

    report: dict = {"installer": str(installer), "checks": {}, "ok": False}
    if not installer.is_file():
        report["error"] = f"installer not found: {installer}"
        print(json.dumps(report, ensure_ascii=False, indent=2))
        return 1

    blockers = [
        name
        for name, exists in (
            ("install_dir", install_dir.exists()),
            ("desktop_shortcut", desktop_lnk.exists()),
            ("start_menu_shortcut", start_lnk.exists()),
            ("uninstall_key", key_exists(UNINSTALL_KEY)),
        )
        if exists
    ]
    if blockers:
        report["error"] = f"pre-existing installation state: {', '.join(blockers)}"
        print(json.dumps(report, ensure_ascii=False, indent=2))
        return 1

    temp_dir = Path(tempfile.mkdtemp(prefix="pdfdecomp-installer-smoke-"))
    protocol_backup = temp_dir / "protocol.reg"
    had_protocol = key_exists(PROTOCOL_KEY)
    backup_ok = True
    if had_protocol:
        exported = run(["reg", "export", REG_PROTOCOL_KEY, str(protocol_backup), "/y"], timeout=30)
        backup_ok = exported.returncode == 0 and protocol_backup.is_file()
        report["checks"]["protocol_backup"] = backup_ok
        if not backup_ok:
            report["error"] = f"could not back up existing protocol key: {exported.stderr.strip()}"
            print(json.dumps(report, ensure_ascii=False, indent=2))
            return 1

    installed = False
    launched_pid: int | None = None
    try:
        result = run([str(installer), "/S"], timeout=180)
        report["checks"]["installer_exit_zero"] = result.returncode == 0
        if result.returncode != 0:
            report["error"] = f"installer exit code {result.returncode}: {result.stderr.strip()}"
            return 1
        installed = True

        report["checks"]["uninstaller_present"] = wait_until(uninstaller.is_file, timeout=120)
        report["checks"]["binary_present"] = exe_path.is_file()
        report["checks"]["desktop_shortcut"] = desktop_lnk.is_file()
        report["checks"]["start_menu_shortcut"] = start_lnk.is_file()
        report["checks"]["desktop_shortcut_target"] = desktop_lnk.is_file() and same_path(shortcut_target(desktop_lnk), exe_path)
        report["checks"]["start_menu_shortcut_target"] = start_lnk.is_file() and same_path(shortcut_target(start_lnk), exe_path)

        protocol_command = reg_default(PROTOCOL_COMMAND_KEY) if key_exists(PROTOCOL_COMMAND_KEY) else ""
        protocol_exe = protocol_command.split('"')[1] if protocol_command.startswith('"') and '"' in protocol_command[1:] else ""
        report["checks"]["protocol_command"] = same_path(protocol_exe, exe_path)
        report["checks"]["uninstall_key"] = key_exists(UNINSTALL_KEY)
        if key_exists(UNINSTALL_KEY):
            report["checks"]["uninstall_display_name"] = reg_value(UNINSTALL_KEY, "DisplayName") == APP_NAME
            install_location = reg_value(UNINSTALL_KEY, "InstallLocation").strip('"')
            report["checks"]["uninstall_location"] = same_path(install_location, install_dir)
            report["checks"]["uninstall_string"] = same_path(reg_value(UNINSTALL_KEY, "UninstallString").strip('"'), uninstaller)

        os.startfile(SMOKE_URI)  # type: ignore[attr-defined]
        process = None

        def process_ready() -> bool:
            nonlocal process
            process = find_installed_process(exe_path)
            return process is not None and bool(process[1])

        wait_until(process_ready, timeout=30)
        process = find_installed_process(exe_path)
        report["checks"]["uri_launch"] = process is not None
        report["checks"]["window_title"] = bool(process and APP_NAME in process[1])
        if process:
            launched_pid = process[0]
            stop_process(launched_pid)
            wait_until(lambda: find_installed_process(exe_path) is None, timeout=15)

        result = run([str(uninstaller), "/S"], timeout=180)
        report["checks"]["uninstaller_exit_zero"] = result.returncode == 0
        wait_until(
            lambda: not install_dir.exists()
            and not desktop_lnk.exists()
            and not start_lnk.exists()
            and not key_exists(UNINSTALL_KEY)
            and not key_exists(PROTOCOL_KEY),
            timeout=120,
        )
        report["checks"]["install_dir_removed"] = not install_dir.exists()
        report["checks"]["desktop_shortcut_removed"] = not desktop_lnk.exists()
        report["checks"]["start_menu_shortcut_removed"] = not start_lnk.exists()
        report["checks"]["uninstall_key_removed"] = not key_exists(UNINSTALL_KEY)
        report["checks"]["protocol_key_removed"] = not key_exists(PROTOCOL_KEY)

        if had_protocol:
            imported = run(["reg", "import", str(protocol_backup)], timeout=30)
            report["checks"]["protocol_restored"] = imported.returncode == 0 and key_exists(PROTOCOL_KEY)
        else:
            report["checks"]["protocol_restored"] = not key_exists(PROTOCOL_KEY)
        installed = install_dir.exists()
    finally:
        if launched_pid is not None:
            stop_process(launched_pid)
        if installed and uninstaller.is_file():
            run([str(uninstaller), "/S"], timeout=180)
            wait_until(
                lambda: not install_dir.exists() and not desktop_lnk.exists() and not start_lnk.exists() and not key_exists(UNINSTALL_KEY),
                timeout=90,
            )
        if had_protocol and backup_ok and protocol_backup.is_file() and not key_exists(PROTOCOL_KEY):
            run(["reg", "import", str(protocol_backup)], timeout=30)
        for child in temp_dir.glob("*"):
            try:
                child.unlink()
            except OSError:
                pass
        try:
            temp_dir.rmdir()
        except OSError:
            pass

    report["ok"] = all(report["checks"].values()) and bool(report["checks"])
    print(json.dumps(report, ensure_ascii=False, indent=2))
    return 0 if report["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
