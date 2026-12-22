#!/usr/bin/env bash
# Deployment-only tests. No images are pulled, built or started.
set -euo pipefail
repository=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd -P)
"${PYTHON3:-python3}" - "$repository" "$BASH" <<'PY'
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import unittest

REPOSITORY = Path(sys.argv[1])
BASH = sys.argv[2]
VERSION = "v1.2.3-rc.1"
NAMESPACE = "ghcr.io/example-org/arcdos"
EPOCH = "1700000000"
MFA_SOURCES = (
    "deploy/compose.keycloak-mfa.yml",
    "deploy/keycloak/compose.arcdos-mfa.yml",
    "deploy/keycloak/mfa/build-provider.sh",
    "deploy/keycloak/mfa/src/io/arcdos/keycloak/MfaRefreshTokenFactory.java",
    "deploy/keycloak/mfa/src/io/arcdos/keycloak/RememberedOtp.java",
    "deploy/keycloak/mfa/src/io/arcdos/keycloak/RememberedOtpFactory.java",
    "deploy/keycloak/mfa/src/io/arcdos/keycloak/SignedMfa.java",
    "deploy/keycloak/mfa/resources/META-INF/services/org.keycloak.authentication.AuthenticatorFactory",
    "deploy/keycloak/mfa/resources/META-INF/services/org.keycloak.protocol.oidc.refresh.RefreshTokenProviderFactory",
)
SOURCES = (
    "scripts/package-release.sh",
    "scripts/prepare-semantic-search.sh",
    "LICENSE",
    "deploy/compose.tunnel.yml",
    "deploy/compose.ai.yml",
    "deploy/compose.extract.yml",
    "deploy/compose.workspaces.yml",
    "deploy/compose.keycloak.yml",
    "deploy/keycloak/compose.yml",
    "deploy/keycloak/compose.arcdos-theme.yml",
    "deploy/keycloak/themes/arcdos/login/theme.properties",
    "deploy/keycloak/themes/arcdos/login/messages/messages_en.properties",
    "deploy/keycloak/themes/arcdos/login/resources/css/arcdos.css",
    "deploy/keycloak/themes/arcdos/login/resources/js/arcdos-flow.js",
    *MFA_SOURCES,
    "deploy/keycloak/.env.example",
    "deploy/workspaces.example.json",
    "docs/deployment/cloudflare-tunnel.md",
    "docs/deployment/local-ai.md",
    "docs/deployment/document-extraction.md",
    "docs/deployment/backup-restore.md",
    "docs/deployment/releases.md",
    "docs/deployment/workspaces.md",
    "docs/deployment/keycloak.md",
    "docs/android.md",
)


class ReleaseBundleTests(unittest.TestCase):
    def setUp(self):
        self.temporary = tempfile.TemporaryDirectory(prefix="arcdos-package-test-")
        self.addCleanup(self.temporary.cleanup)
        self.root = Path(self.temporary.name)
        self.fixture = self.root / "checkout"
        for relative in SOURCES:
            target = self.fixture / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(REPOSITORY / relative, target)
        # All values are synthetic. None may appear anywhere in the release.
        for relative in (".env", ".env.production", "models/model.onnx", "data/files/private.txt", ".git/config"):
            target = self.fixture / relative
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_text("synthetic-private-marker-do-not-package\n", encoding="utf-8")
        self.environment = {key: value for key, value in os.environ.items() if not key.startswith(("ARCDOS_", "COMPOSE_"))}
        self.environment["SOURCE_DATE_EPOCH"] = EPOCH
        self.environment["PYTHON3"] = sys.executable.replace("\\", "/")

    def package(self, output="release", version=VERSION, namespace=NAMESPACE, succeeds=True, environment=None):
        output = self.root / output
        environment = dict(environment or self.environment)
        environment.update({
            "RELEASE_TEST_SCRIPT": str(self.fixture / "scripts/package-release.sh"),
            "RELEASE_TEST_VERSION": version,
            "RELEASE_TEST_NAMESPACE": namespace,
            "RELEASE_TEST_OUTPUT": str(output),
        })
        # Environment transport preserves unusual characters across Windows/MSYS argv conversion.
        result = subprocess.run(
            [BASH, "-c", 'exec "$BASH" "$RELEASE_TEST_SCRIPT" "$RELEASE_TEST_VERSION" "$RELEASE_TEST_NAMESPACE" "$RELEASE_TEST_OUTPUT"'],
            env=environment, text=True, capture_output=True,
        )
        if succeeds:
            self.assertEqual(result.returncode, 0, result.stderr)
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout)
        return output, result

    def unpack(self, output):
        destination = self.root / "isolated-vm"
        destination.mkdir()
        with tarfile.open(output / f"arcdos-{VERSION}-linux-amd64.tar.gz") as archive:
            archive.extractall(destination, filter="data")
        return destination / f"arcdos-{VERSION}"

    def test_reproducible_allowlisted_archive_and_checksum(self):
        first, _ = self.package()
        for path in self.fixture.rglob("*"):
            os.utime(path, (1800000000, 1800000000))
        second, _ = self.package("second")
        archive_name = f"arcdos-{VERSION}-linux-amd64.tar.gz"
        contents = (first / archive_name).read_bytes()
        self.assertEqual(contents, (second / archive_name).read_bytes())
        self.assertEqual(set(path.name for path in first.iterdir()), {archive_name, "SHA256SUMS"})
        self.assertEqual((first / "SHA256SUMS").read_text(), f"{hashlib.sha256(contents).hexdigest()}  {archive_name}\n")
        with tarfile.open(first / archive_name) as archive:
            members = archive.getmembers()
            self.assertEqual([member.name for member in members], sorted(member.name for member in members))
            files = {member.name.split("/", 1)[1]: archive.extractfile(member).read() for member in members if member.isfile()}
            self.assertEqual(set(files), {
                "LICENSE", "scripts/prepare-semantic-search.sh", "deploy/compose.tunnel.yml",
                "deploy/compose.ai.yml", "deploy/compose.extract.yml", ".env.example", "VERSION", "RELEASE.json", "README.md",
                "deploy/compose.workspaces.yml",
                "deploy/compose.keycloak.yml",
                "deploy/keycloak/compose.yml",
                "deploy/keycloak/compose.arcdos-theme.yml",
                "deploy/keycloak/themes/arcdos/login/theme.properties",
                "deploy/keycloak/themes/arcdos/login/messages/messages_en.properties",
                "deploy/keycloak/themes/arcdos/login/resources/css/arcdos.css",
                "deploy/keycloak/themes/arcdos/login/resources/js/arcdos-flow.js",
                "deploy/keycloak/.env.example", "deploy/workspaces.example.json",
                *MFA_SOURCES,
                *(relative for relative in SOURCES if relative.startswith("docs/")),
            })
            for member in members:
                self.assertEqual((member.uid, member.gid, member.mtime), (0, 0, int(EPOCH)))
                self.assertFalse(member.issym() or member.islnk())
            for name, data in files.items():
                self.assertNotIn(b"synthetic-private-marker", data, name)
                self.assertNotIn(b"\r\n", data, name)
            self.assertIn(b"ARCDOS_AUTH_ENABLED=true", files[".env.example"])
            self.assertEqual(files["VERSION"], (VERSION + "\n").encode())
            release = json.loads(files["RELEASE.json"])
            self.assertEqual(release["images"]["server"], f"{NAMESPACE}/server:{VERSION}")

    def test_invalid_versions_namespaces_and_epoch_are_rejected(self):
        for version in ("1.2.3", "v01.2.3", "v1.2", "v1.2.3-01", "v1.2.3-rc..1", "v1.2.3+build", "v1.2.3;touch marker", "v1.2.3\n"):
            with self.subTest(version=version):
                self.package(version=version, succeeds=False)
        for namespace in ("ghcr.io/Owner/repo", "docker.io/owner/repo", "ghcr.io/owner", "ghcr.io/a/b:tag", "ghcr.io/a/../b", "ghcr.io/a/b $(touch marker)", "ghcr.io/a/b\n"):
            with self.subTest(namespace=namespace):
                self.package(namespace=namespace, succeeds=False)
        for epoch in ("-1", "1.5", "not-a-date", "4294967296"):
            with self.subTest(epoch=epoch):
                environment = dict(self.environment, SOURCE_DATE_EPOCH=epoch)
                self.package(environment=environment, succeeds=False)
        self.assertFalse((self.root / "release").exists())

    def test_stable_and_prerelease_tags_are_supported(self):
        for version in ("v0.0.0", "v1.2.3", "v1.2.3-rc.1", "v0.0.0-dev.123", "v1.2.3-0", "v1.2.3-alpha-1"):
            with self.subTest(version=version):
                self.package(output=version, version=version)

    def test_unsafe_targets_and_existing_outputs_are_not_modified(self):
        for target in (self.fixture, self.fixture.parent, Path(self.fixture.anchor)):
            with self.subTest(target=target):
                self.package(output=target, succeeds=False)
        file_target = self.root / "regular-file"
        file_target.write_text("synthetic-original")
        self.package(output=file_target, succeeds=False)
        self.assertEqual(file_target.read_text(), "synthetic-original")
        output, _ = self.package()
        before = {path.name: path.read_bytes() for path in output.iterdir()}
        self.package(succeeds=False)
        self.assertEqual(before, {path.name: path.read_bytes() for path in output.iterdir()})

    def test_source_links_and_unexpected_builds_fail_closed(self):
        compose = self.fixture / "deploy/compose.ai.yml"
        original = compose.read_text(encoding="utf-8")
        compose.write_text(original.replace("  server:\n", "  server:\n    build: ../secret\n"), encoding="utf-8")
        self.package(succeeds=False)
        compose.write_text(original, encoding="utf-8")
        source = self.fixture / "LICENSE"
        source.unlink()
        try:
            source.symlink_to(self.fixture / ".env")
        except OSError:
            return  # Windows without symlink privileges; Linux CI exercises this case.
        self.package(succeeds=False)

    def test_keycloak_compose_resolves_from_a_separate_directory(self):
        output, _ = self.package()
        bundle = self.unpack(output)
        project = self.root / "standalone-keycloak"
        shutil.copytree(bundle / "deploy/keycloak", project)
        shutil.rmtree(bundle)
        (project / ".env").write_text(
            "KEYCLOAK_PUBLIC_ORIGIN=https://auth.example.com\nKEYCLOAK_DB_PASSWORD=fixture-password\n"
            "KEYCLOAK_ARCDOS_MFA_SIGNING_KEY_PATH=/etc/synthetic/mfa-key\n",
            encoding="utf-8",
        )
        result = subprocess.run(
            ["docker", "compose", "-f", "compose.yml", "-f", "compose.arcdos-theme.yml",
             "-f", "compose.arcdos-mfa.yml", "config", "--format", "json"], cwd=project,
            env=self.environment, text=True, capture_output=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        config = json.loads(result.stdout)
        services = config["services"]
        self.assertEqual(set(services), {"keycloak", "postgres"})
        self.assertEqual(services["keycloak"]["ports"][0]["host_ip"], "127.0.0.1")
        self.assertNotIn("ports", services["postgres"])
        mounts = {mount["target"]: mount for mount in services["keycloak"]["volumes"]}
        theme = mounts["/opt/keycloak/themes/arcdos"]
        self.assertEqual(theme["source"], str((project / "themes/arcdos").resolve()))
        self.assertEqual(theme["target"], "/opt/keycloak/themes/arcdos")
        self.assertTrue(theme["read_only"])
        jar = mounts["/opt/keycloak/providers/arcdos-mfa.jar"]
        self.assertEqual(jar["source"], str((project / "arcdos-mfa.jar").resolve()))
        self.assertTrue(jar["read_only"])
        self.assertTrue(mounts["/run/arcdos-mfa-signing-key"]["read_only"])
        self.assertTrue(config["networks"]["database"]["internal"])
        self.assertEqual(services["postgres"]["volumes"][0]["type"], "volume")

    def test_isolated_compose_preserves_custom_paths_and_private_workers(self):
        self.assertIsNotNone(shutil.which("docker"), "Docker Compose is required for release configuration checks")
        output, _ = self.package()
        bundle = self.unpack(output)
        # Remove every source input so a passing config cannot depend on the checkout.
        shutil.rmtree(self.fixture)
        settings = (bundle / ".env.example").read_text(encoding="utf-8")
        replacements = {
            "ARCDOS_DATA_PATH=/srv/arcdos/data": "ARCDOS_DATA_PATH=/srv/synthetic/custom-data",
            "ARCDOS_AI_MODEL_DIR=/srv/arcdos/models/minilm": "ARCDOS_AI_MODEL_DIR=/srv/synthetic/custom-models",
            "ARCDOS_AI_TOKEN_PATH=/etc/arcdos/ai-token": "ARCDOS_AI_TOKEN_PATH=/etc/synthetic/custom-token",
            "ARCDOS_HOST_PORT=8081": "ARCDOS_HOST_PORT=18081",
            "ARCDOS_WORKSPACES_CONFIG_PATH=/etc/arcdos/workspaces.json": "ARCDOS_WORKSPACES_CONFIG_PATH=/etc/synthetic/workspaces.json",
            "ARCDOS_WORKSPACE_PASSWORD_HASH_PATH=/etc/arcdos/workspace-password.hash": "ARCDOS_WORKSPACE_PASSWORD_HASH_PATH=/etc/synthetic/vault-password.hash",
        }
        for old, new in replacements.items():
            settings = settings.replace(old, new)
        settings += "\nARCDOS_OIDC_ISSUER=https://auth.example.com/realms/home\n"
        settings += "ARCDOS_OIDC_CLIENT_SECRET_PATH=/etc/synthetic/keycloak-secret\n"
        settings += "ARCDOS_MFA_SIGNING_KEY_PATH=/etc/synthetic/mfa-key\n"
        settings += "ARCDOS_MFA_EDGE_TOKEN_PATH=/etc/synthetic/edge-token\n"
        (bundle / ".env").write_text(settings, encoding="utf-8")
        for overlays, expected in (
            ((), {"server"}),
            (("ai",), {"server", "ai-worker"}),
            (("extract",), {"server", "extract-worker"}),
            (("ai", "extract"), {"server", "ai-worker", "extract-worker"}),
            (("workspaces",), {"server"}),
            (("keycloak",), {"server"}),
            (("keycloak", "keycloak-mfa"), {"server"}),
            (("ai", "extract", "workspaces"), {"server", "ai-worker", "extract-worker"}),
        ):
            with self.subTest(overlays=overlays):
                command = ["docker", "compose", "--env-file", ".env", "-f", "deploy/compose.tunnel.yml"]
                for overlay in overlays:
                    command.extend(["-f", f"deploy/compose.{overlay}.yml"])
                command.extend(["config", "--format", "json", "--no-path-resolution"])
                result = subprocess.run(command, cwd=bundle, env=self.environment, text=True, capture_output=True)
                self.assertEqual(result.returncode, 0, result.stderr)
                config = json.loads(result.stdout)
                services = config["services"]
                self.assertEqual(set(services), expected)
                for name, service in services.items():
                    self.assertNotIn("build", service)
                    self.assertEqual(service["image"], f"{NAMESPACE}/{name}:{VERSION}")
                    mounts = {mount["target"]: mount for mount in service.get("volumes", [])}
                    if name == "server":
                        if "ai" in overlays:
                            self.assertEqual(service["environment"]["ARCDOS_AI_FACE_MAX_FILE_MB"], "100")
                        self.assertEqual(mounts["/data"]["source"], "/srv/synthetic/custom-data")
                        self.assertTrue(service["read_only"])
                        self.assertIn(
                            "/tmp:rw,noexec,nosuid,nodev,size=128m,mode=0700,uid=10001,gid=10001",
                            service["tmpfs"],
                        )
                        self.assertEqual(service["environment"]["ARCDOS_AUTH_ENABLED"], "true")
                        self.assertEqual(service["ports"][0]["host_ip"], "127.0.0.1")
                        self.assertEqual(str(service["ports"][0]["published"]), "18081")
                    else:
                        self.assertNotIn("ports", service)
                        self.assertNotIn("/data", mounts)
                        self.assertTrue(all(config["networks"][network].get("internal") for network in service["networks"]))
                    if name != "server" or any(overlay in ("ai", "extract") for overlay in overlays):
                        self.assertEqual(mounts["/run/arcdos-ai-token"]["source"], "/etc/synthetic/custom-token")
                    if name == "server" and "keycloak" in overlays:
                        self.assertEqual(service["environment"]["ARCDOS_AUTH_PROVIDER"], "keycloak")
                        self.assertTrue(mounts["/run/arcdos-oidc-secret"]["read_only"])
                        self.assertEqual(mounts["/run/arcdos-oidc-secret"]["source"], "/etc/synthetic/keycloak-secret")
                    if name == "server" and "keycloak-mfa" in overlays:
                        self.assertTrue(mounts["/run/arcdos-mfa-signing-key"]["read_only"])
                        self.assertTrue(mounts["/run/arcdos-mfa-edge-token"]["read_only"])
                    if name == "server" and "workspaces" in overlays:
                        self.assertEqual(service["environment"]["ARCDOS_WORKSPACES_FILE"], "/run/arcdos-workspaces.json")
                        self.assertTrue(mounts["/run/arcdos-workspace-password.hash"]["read_only"])
                        self.assertTrue(mounts["/run/arcdos-workspaces.json"]["read_only"])
                        self.assertEqual(mounts["/run/arcdos-workspace-password.hash"]["source"], "/etc/synthetic/vault-password.hash")
                        self.assertEqual(mounts["/run/arcdos-workspaces.json"]["source"], "/etc/synthetic/workspaces.json")
                        self.assertNotIn("/workspaces/secure", mounts)
                    if name == "ai-worker":
                        self.assertEqual(mounts["/models"]["source"], "/srv/synthetic/custom-models")
                        self.assertEqual(service["environment"]["ARCDOS_AI_FACE_MATCHING"], "true")
                        self.assertEqual(service["environment"]["ARCDOS_AI_FACE_MAX_FILE_MB"], "100")

    def test_face_matching_can_be_explicitly_disabled_in_release_compose(self):
        output, _ = self.package()
        bundle = self.unpack(output)
        (bundle / ".env").write_bytes((bundle / ".env.example").read_bytes())
        result = subprocess.run(
            ["docker", "compose", "--env-file", ".env", "-f", "deploy/compose.tunnel.yml",
             "-f", "deploy/compose.ai.yml", "config", "--format", "json"],
            cwd=bundle, env=dict(self.environment, ARCDOS_AI_FACE_MATCHING="false"),
            text=True, capture_output=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        worker = json.loads(result.stdout)["services"]["ai-worker"]
        self.assertEqual(worker["environment"]["ARCDOS_AI_FACE_MATCHING"], "false")

    def test_face_file_limit_propagates_to_both_server_and_worker(self):
        output, _ = self.package()
        bundle = self.unpack(output)
        (bundle / ".env").write_bytes((bundle / ".env.example").read_bytes())
        result = subprocess.run(
            ["docker", "compose", "--env-file", ".env", "-f", "deploy/compose.tunnel.yml",
             "-f", "deploy/compose.ai.yml", "config", "--format", "json"],
            cwd=bundle, env=dict(self.environment, ARCDOS_AI_FACE_MAX_FILE_MB="25"),
            text=True, capture_output=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        services = json.loads(result.stdout)["services"]
        for service in ("server", "ai-worker"):
            self.assertEqual(services[service]["environment"]["ARCDOS_AI_FACE_MAX_FILE_MB"], "25")


unittest.main(argv=[sys.argv[0]], verbosity=2)
PY
