"""Create and verify a drag-to-Applications macOS disk image."""

import argparse
import json
import os
import shutil
import subprocess
import tempfile
from pathlib import Path


def run(*args: str | Path, capture: bool = False) -> subprocess.CompletedProcess[str]:
    result = subprocess.run(
        [str(arg) for arg in args],
        check=False,
        text=True,
        capture_output=capture,
    )
    if result.returncode:
        detail = result.stderr.strip() if capture else ""
        raise RuntimeError(f"Command failed ({result.returncode}): {args[0]} {detail}")
    return result


def notarize(path: Path, key_path: Path) -> None:
    authentication = [
        "--key",
        key_path,
        "--key-id",
        os.environ["APPLE_API_KEY_ID"],
        "--issuer",
        os.environ["APPLE_API_ISSUER_ID"],
    ]
    result = run(
        "xcrun",
        "notarytool",
        "submit",
        path,
        *authentication,
        "--wait",
        "--output-format",
        "json",
        capture=True,
    )
    try:
        response = json.loads(result.stdout)
        status = response["status"]
    except (KeyError, json.JSONDecodeError) as error:
        raise RuntimeError(f"Apple notarization returned an unreadable response: {result.stdout}") from error
    if status != "Accepted":
        details = result.stdout
        if response.get("id"):
            try:
                details = run(
                    "xcrun",
                    "notarytool",
                    "log",
                    response["id"],
                    *authentication,
                    "--output-format",
                    "json",
                    capture=True,
                ).stdout
            except RuntimeError as error:
                details += f"\nCould not retrieve Apple's notarization log: {error}"
        raise RuntimeError(f"Apple notarization did not accept {path.name}: {details}")
    print(f"Apple notarization accepted {path.name}")


def verify_image(image: Path, notarized: bool, signed: bool = True) -> None:
    with tempfile.TemporaryDirectory(prefix="tomato-dmg-verify-") as directory:
        mount = Path(directory) / "mount"
        mount.mkdir()
        run("hdiutil", "attach", "-nobrowse", "-readonly", "-mountpoint", mount, image)
        try:
            app = mount / "Tomato.app"
            applications = mount / "Applications"
            if not app.is_dir() or not applications.is_symlink():
                raise RuntimeError("DMG must contain Tomato.app and an Applications shortcut")
            if os.readlink(applications) != "/Applications":
                raise RuntimeError("DMG Applications shortcut must point to /Applications")
            run("codesign", "--verify", "--deep", "--strict", app)
            if notarized:
                run("xcrun", "stapler", "validate", app)
        finally:
            run("hdiutil", "detach", mount)
    if signed:
        run("codesign", "--verify", "--strict", image)
    if notarized:
        run("xcrun", "stapler", "validate", image)


def build_image(stage: Path, output: Path, notarization: bool) -> None:
    app = stage / "Tomato.app"
    if not app.is_dir():
        raise RuntimeError(f"Missing macOS app bundle: {app}")

    identity = os.environ.get("MACOS_CODESIGN_IDENTITY")
    if notarization:
        required = [
            "APPLE_API_KEY_ID",
            "APPLE_API_ISSUER_ID",
            "APPLE_API_PRIVATE_KEY",
        ]
        missing = [name for name in required if not os.environ.get(name)]
        if not identity:
            missing.append("MACOS_CODESIGN_IDENTITY (import a Developer ID Application certificate first)")
        if missing:
            raise RuntimeError(
                "Notarized macOS publishing requires GitHub Actions secrets "
                "MACOS_CERTIFICATE_P12_BASE64, MACOS_CERTIFICATE_PASSWORD, "
                "APPLE_API_KEY_ID, APPLE_API_ISSUER_ID, and APPLE_API_PRIVATE_KEY. "
                f"Missing: {', '.join(missing)}"
            )

    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="tomato-dmg-") as directory:
        work = Path(directory)
        if notarization:
            key_path = work / "AuthKey.p8"
            key_path.write_text(os.environ["APPLE_API_PRIVATE_KEY"], encoding="utf-8")
            key_path.chmod(0o600)
            app_zip = work / "Tomato-app.zip"
            run("ditto", "-c", "-k", "--keepParent", "--sequesterRsrc", app, app_zip)
            notarize(app_zip, key_path)
            run("xcrun", "stapler", "staple", app)
            run("xcrun", "stapler", "validate", app)

        image_root = work / "image"
        image_root.mkdir()
        shutil.copytree(app, image_root / "Tomato.app", symlinks=True)
        (image_root / "Applications").symlink_to("/Applications")
        # Leave room for filesystem metadata beyond hdiutil's source estimate.
        mebibyte = 1024 * 1024
        payload = sum(path.lstat().st_size for path in image_root.rglob("*"))
        payload_mib = (payload + mebibyte - 1) // mebibyte
        image_mib = payload_mib + max(64, payload_mib // 4)
        run(
            "hdiutil",
            "create",
            "-volname",
            "Tomato",
            "-srcfolder",
            image_root,
            "-size",
            f"{image_mib}m",
            "-ov",
            "-format",
            "UDZO",
            output,
        )
        if identity:
            run("codesign", "--force", "--timestamp", "--sign", identity, output)
        if notarization:
            notarize(output, key_path)
            run("xcrun", "stapler", "staple", output)
        verify_image(output, notarization, signed=bool(identity))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", type=Path, help="Staged portable macOS release")
    parser.add_argument("--output", type=Path, help="Output DMG path")
    parser.add_argument("--notarize", action="store_true", help="Require Developer ID signing and Apple notarization")
    parser.add_argument("--verify", type=Path, help="Mount and verify an existing notarized DMG")
    args = parser.parse_args()
    try:
        if args.verify:
            verify_image(args.verify.resolve(strict=True), notarized=True)
        else:
            if not args.stage or not args.output:
                parser.error("--stage and --output are required when building a DMG")
            build_image(args.stage.resolve(strict=True), args.output.resolve(), args.notarize)
    except (OSError, RuntimeError) as error:
        parser.exit(1, f"{error}\n")
