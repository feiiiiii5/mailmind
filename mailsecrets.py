"""Resolve the Proton Mail Bridge password without hard-coding it in source.

Resolution order (first hit wins):
  1. env    MAILMIND_PROTON_BRIDGE_PASS   (an override, for one run)
  2. vault  `vault get mailmind proton.bridge_password`   (~/hub/vault;
     MAILMIND_VAULT names another `vault` binary)

The Bridge password is account-specific and made by Bridge for local apps
(`info` in `protonmail-bridge --cli` shows it); store a new one with
`vault set mailmind proton.bridge_password`.
"""
import os
import subprocess
import pathlib

VAULT = os.environ.get("MAILMIND_VAULT", str(pathlib.Path.home() / "hub" / "vault" / "bin" / "vault"))
_cache = {}


def proton_bridge_pass():
    if "pw" in _cache:
        return _cache["pw"]
    pw = os.environ.get("MAILMIND_PROTON_BRIDGE_PASS")
    if not pw and pathlib.Path(VAULT).exists():
        r = subprocess.run([VAULT, "get", "mailmind", "proton.bridge_password"],
                           capture_output=True, text=True, timeout=30)
        if r.returncode == 0:
            pw = r.stdout.strip()
    if not pw:
        raise RuntimeError(
            "Proton Bridge password not configured: vault set mailmind proton.bridge_password "
            "(or MAILMIND_PROTON_BRIDGE_PASS for one run).")
    _cache["pw"] = pw
    return pw
