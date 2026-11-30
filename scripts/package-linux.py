"""Build native Debian and RPM packages for the Linux release."""

import argparse
import hashlib
import shutil
import subprocess
import tarfile
import tempfile
from pathlib import Path


ARCHITECTURES = {
    "linux-x64": ("amd64", "x86_64"),
    "linux-arm64": ("arm64", "aarch64"),
}


def run(*args: str | Path, capture: bool = False, cwd: Path | None = None) -> str:
    result = subprocess.run(
        [str(arg) for arg in args],
        check=False,
        text=True,
        capture_output=capture,
        cwd=cwd,
    )
    if result.returncode:
        detail = result.stderr.strip() if capture else ""
        raise RuntimeError(f"Command failed ({result.returncode}): {args[0]} {detail}")
    return result.stdout if capture else ""


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def write_checksum(path: Path) -> None:
    path.with_name(path.name + ".sha256").write_text(
        f"{sha256(path)}  {path.name}\n", encoding="utf-8", newline="\n"
    )


def desktop_entry() -> str:
    return (
        "[Desktop Entry]\n"
        "Type=Application\n"
        "Name=Tomato\n"
        "Comment=Database, remote connection, and file management\n"
        "Exec=/usr/bin/tomato\n"
        "Terminal=false\n"
        "Categories=Development;Database;Utility;\n"
        "StartupNotify=true\n"
    )


def install_links(root: Path) -> None:
    binaries = root / "usr/bin"
    applications = root / "usr/share/applications"
    binaries.mkdir(parents=True, exist_ok=True)
    applications.mkdir(parents=True, exist_ok=True)
    (binaries / "tomato").symlink_to("/opt/tomato/tomato")
    (binaries / "tomato-cli").symlink_to("/opt/tomato/tomato-cli")
    (applications / "tomato.desktop").write_text(desktop_entry(), encoding="utf-8", newline="\n")


def build_deb(stage: Path, output: Path, version: str, architecture: str) -> None:
    package_root = output.parent / f".tomato-deb-{architecture}"
    package_root.mkdir()
    try:
        install_root = package_root / "opt/tomato"
        shutil.copytree(stage, install_root, symlinks=True)
        install_links(package_root)
        debian_dir = package_root / "debian"
        debian_dir.mkdir()
        (debian_dir / "control").write_text(
            "Source: tomato\n"
            "Section: devel\n"
            "Priority: optional\n"
            "Maintainer: Tomato contributors <noreply@github.com>\n"
            "Standards-Version: 4.6.2\n\n"
            "Package: tomato\n"
            "Architecture: any\n"
            "Description: Native database and connection management application\n",
            encoding="utf-8",
            newline="\n",
        )
        control_dir = package_root / "DEBIAN"
        control_dir.mkdir()
        dependencies = run(
            "dpkg-shlibdeps",
            "-O",
            "-eopt/tomato/tomato",
            "-eopt/tomato/tomato-cli",
            capture=True,
            cwd=package_root,
        )
        dependency_line = next(
            (line.split("=", 1)[1].strip() for line in dependencies.splitlines() if line.startswith("shlibs:Depends=")),
            "",
        )
        fields = [
            "Package: tomato",
            f"Version: {version}",
            f"Architecture: {architecture}",
            "Maintainer: Tomato contributors <noreply@github.com>",
            "Section: devel",
            "Priority: optional",
            "Description: Native database and connection management application",
        ]
        if dependency_line:
            fields.insert(4, f"Depends: {dependency_line}")
        (control_dir / "control").write_text("\n".join(fields) + "\n", encoding="utf-8", newline="\n")
        shutil.rmtree(debian_dir)
        run("dpkg-deb", "--build", "--root-owner-group", package_root, output)
        reported_arch = run("dpkg-deb", "--field", output, "Architecture", capture=True).strip()
        if reported_arch != architecture:
            raise RuntimeError(f"Expected DEB architecture {architecture}, got {reported_arch}")
        contents = run("dpkg-deb", "--contents", output, capture=True)
        if "/usr/bin/tomato" not in contents or "/usr/share/applications/tomato.desktop" not in contents:
            raise RuntimeError("The DEB package is missing its command links or desktop entry")
    finally:
        shutil.rmtree(package_root, ignore_errors=True)


def build_rpm(stage: Path, output: Path, version: str, architecture: str) -> None:
    with tempfile.TemporaryDirectory(prefix="tomato-rpm-") as directory:
        top = Path(directory)
        for name in ("BUILD", "BUILDROOT", "RPMS", "SOURCES", "SPECS", "SRPMS"):
            (top / name).mkdir()
        source = top / "SOURCES/tomato-stage.tar.gz"
        with tarfile.open(source, "w:gz") as archive:
            archive.add(stage, arcname="stage", recursive=True)
        spec = top / "SPECS/tomato.spec"
        spec.write_text(
            f"""Name: tomato
Version: {version}
Release: 1%{{?dist}}
Summary: Native database and connection management application
License: MIT
BuildArch: {architecture}
AutoReqProv: yes
Source0: tomato-stage.tar.gz

%description
Tomato is a native database, remote connection, and file management application.

%prep
%setup -q -n stage

%build

%install
mkdir -p %{{buildroot}}/opt/tomato %{{buildroot}}/usr/bin %{{buildroot}}/usr/share/applications
cp -a . %{{buildroot}}/opt/tomato/
ln -s /opt/tomato/tomato %{{buildroot}}/usr/bin/tomato
ln -s /opt/tomato/tomato-cli %{{buildroot}}/usr/bin/tomato-cli
cat > %{{buildroot}}/usr/share/applications/tomato.desktop <<'EOF'
{desktop_entry()}EOF

%files
/opt/tomato
/usr/bin/tomato
/usr/bin/tomato-cli
/usr/share/applications/tomato.desktop
""",
            encoding="utf-8",
            newline="\n",
        )
        run("rpmbuild", "-bb", "--define", f"_topdir {top}", spec)
        package = next((top / "RPMS").rglob("tomato-*.rpm"), None)
        if package is None:
            raise RuntimeError("rpmbuild completed without producing a package")
        reported_arch = run("rpm", "-qp", "--qf", "%{ARCH}", package, capture=True).strip()
        if reported_arch != architecture:
            raise RuntimeError(f"Expected RPM architecture {architecture}, got {reported_arch}")
        shutil.copy2(package, output)


def package(stage: Path, output_dir: Path, version: str, platform: str) -> None:
    if platform not in ARCHITECTURES:
        raise ValueError(f"Unsupported Linux platform: {platform}")
    deb_arch, rpm_arch = ARCHITECTURES[platform]
    output_dir.mkdir(parents=True, exist_ok=True)
    deb = output_dir / f"tomato-{version}-{platform}.deb"
    rpm = output_dir / f"tomato-{version}-{platform}.rpm"
    build_deb(stage, deb, version, deb_arch)
    write_checksum(deb)
    build_rpm(stage, rpm, version, rpm_arch)
    write_checksum(rpm)
    print(f"Built {deb.name} and {rpm.name}")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--stage", type=Path, required=True)
    parser.add_argument("--output-dir", type=Path, required=True)
    parser.add_argument("--version", required=True)
    parser.add_argument("--platform", required=True, choices=sorted(ARCHITECTURES))
    args = parser.parse_args()
    try:
        package(args.stage.resolve(strict=True), args.output_dir.resolve(), args.version, args.platform)
    except (OSError, RuntimeError, ValueError) as error:
        parser.exit(1, f"{error}\n")
