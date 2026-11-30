"""Prepare a temporary CI keychain for Developer ID signing."""

import base64
import os
import re
import secrets
import subprocess
from pathlib import Path


def run(*args: str | Path) -> str:
    result = subprocess.run(
        [str(arg) for arg in args],
        check=False,
        text=True,
        capture_output=True,
    )
    if result.returncode:
        raise RuntimeError(result.stderr.strip() or f"Command failed: {args[0]}")
    return result.stdout.strip()


def prepare_keychain() -> None:
    encoded = os.environ.get("MACOS_CERTIFICATE_P12_BASE64", "")
    password = os.environ.get("MACOS_CERTIFICATE_PASSWORD", "")
    missing = [
        name
        for name, value in [
            ("MACOS_CERTIFICATE_P12_BASE64", encoded),
            ("MACOS_CERTIFICATE_PASSWORD", password),
            ("APPLE_API_KEY_ID", os.environ.get("APPLE_API_KEY_ID", "")),
            ("APPLE_API_ISSUER_ID", os.environ.get("APPLE_API_ISSUER_ID", "")),
            ("APPLE_API_PRIVATE_KEY", os.environ.get("APPLE_API_PRIVATE_KEY", "")),
        ]
        if not value
    ]
    if missing:
        raise RuntimeError(
            "Configure the GitHub Actions secrets required for notarized macOS releases: "
            + ", ".join(missing)
        )

    runner_temp = Path(os.environ["RUNNER_TEMP"])
    keychain = runner_temp / "tomato-signing.keychain-db"
    keychain_password = secrets.token_urlsafe(32)
    certificate = runner_temp / "tomato-signing.p12"
    try:
        certificate.write_bytes(base64.b64decode(re.sub(r"\s+", "", encoded), validate=True))
        certificate.chmod(0o600)
        run("security", "create-keychain", "-p", keychain_password, keychain)
        run("security", "set-keychain-settings", "-lut", "21600", keychain)
        run("security", "unlock-keychain", "-p", keychain_password, keychain)
        run(
            "security",
            "import",
            certificate,
            "-k",
            keychain,
            "-P",
            password,
            "-T",
            "/usr/bin/codesign",
            "-T",
            "/usr/bin/security",
        )
        run(
            "security",
            "set-key-partition-list",
            "-S",
            "apple-tool:,apple:,codesign:",
            "-s",
            "-k",
            keychain_password,
            keychain,
        )
        run("security", "list-keychains", "-d", "user", "-s", keychain)
        run("security", "default-keychain", "-d", "user", "-s", keychain)
        identities = run("security", "find-identity", "-v", "-p", "codesigning", keychain)
        match = re.search(r'"([^"]*Developer ID Application:[^"]+)"', identities)
        if not match:
            raise RuntimeError("The imported certificate is not a valid Developer ID Application identity.")
        github_env = Path(os.environ["GITHUB_ENV"])
        with github_env.open("a", encoding="utf-8") as output:
            output.write(f"MACOS_CODESIGN_IDENTITY={match.group(1)}\n")
            output.write(f"MACOS_SIGNING_KEYCHAIN={keychain}\n")
        print("Imported Developer ID Application identity into the temporary runner keychain.")
    finally:
        certificate.unlink(missing_ok=True)


if __name__ == "__main__":
    try:
        prepare_keychain()
    except (OSError, RuntimeError, ValueError) as error:
        raise SystemExit(str(error)) from error
