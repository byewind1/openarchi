#!/usr/bin/env python3
"""Unit tests for the CI packaging helpers (no third-party dependencies).

Covers `scripts/package.py` CFBundleVersion derivation, the `.sha256` sidecar
byte rules and `scripts/audit-package.py` archive checks. This file is a local
verification tool only; it is not imported by or bundled into any package.
Run: python3 scripts/test_ci_packaging_units.py
"""
import importlib.util
import json
import plistlib
import re
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
APPLE_BUNDLE_VERSION = re.compile(r'^[0-9]+(?:\.[0-9]+){0,2}$')

_failures = []


def check(condition, message):
    print(('PASS ' if condition else 'FAIL ') + message)
    if not condition:
        _failures.append(message)


def raises(call, exc=ValueError):
    try:
        call()
    except exc:
        return True
    return False


def load(name, rel):
    spec = importlib.util.spec_from_file_location(name, ROOT / rel)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def test_bundle_version(package):
    print('\n# bundle_version')
    ci = package.bundle_version('0.5.0-rc.1', '42')
    check(ci == '0.5.42', f'CI uses <major>.<minor>.<run_number>: {ci} == 0.5.42')
    check(ci.count('.') == 2 and bool(APPLE_BUNDLE_VERSION.match(ci)),
          f'CI version is strictly 3 Apple segments: {ci}')
    local = package.bundle_version('0.5.0-rc.1', None)
    check(local == '0.5.0', f'local fallback strips pre-release: {local} == 0.5.0')
    check(local.count('.') == 2 and bool(APPLE_BUNDLE_VERSION.match(local)),
          f'local version is strictly 3 Apple segments: {local}')
    check(raises(lambda: package.bundle_version('0.5.0.42', None)),
          '4-segment input rejected locally (explicit raise, not truncation)')
    check(raises(lambda: package.bundle_version('0.5.0.42', '42')),
          '4-segment input rejected in CI (explicit raise)')
    check(raises(lambda: package.bundle_version('0.5.0', 'abc')),
          'non-numeric run_number rejected')


def test_apple_regex():
    print('\n# CFBundleVersion regex ^[0-9]+(\\.[0-9]+){0,2}$')
    check(bool(APPLE_BUNDLE_VERSION.match('0.5.42')), 'accept 0.5.42')
    check(bool(APPLE_BUNDLE_VERSION.match('0.5.0')), 'accept 0.5.0')
    check(bool(APPLE_BUNDLE_VERSION.match('1')), 'accept 1')
    check(not APPLE_BUNDLE_VERSION.match('0.5.0.42'), 'reject 0.5.0.42')
    check(not APPLE_BUNDLE_VERSION.match('v0.5.42'), 'reject v0.5.42')
    check(not APPLE_BUNDLE_VERSION.match('0.5.-1'), 'reject 0.5.-1')


def test_sha256(audit):
    print('\n# .sha256 sidecar bytes')
    digest = 'a' * 64
    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        archive = tmp / 'OpenArchi-0.5.0-macOS-arm64.zip'
        archive.write_bytes(b'x')
        sidecar = tmp / (archive.name + '.sha256')
        sidecar.write_bytes((digest + '  ' + archive.name + '\n').encode('ascii'))
        check(not raises(lambda: audit.check_checksum(archive, require=True)),
              'LF sidecar accepted')
        sidecar.write_bytes((digest + '  ' + archive.name + '\r\n').encode('ascii'))
        check(raises(lambda: audit.check_checksum(archive, require=True)),
              'CRLF sidecar rejected')
        sidecar.write_bytes((digest + '  ' + archive.name).encode('ascii'))
        check(raises(lambda: audit.check_checksum(archive, require=True)),
              'sidecar without trailing newline rejected')
        sidecar.unlink()
        check(raises(lambda: audit.check_checksum(archive, require=True)),
              'missing sidecar rejected when required')
        check(not raises(lambda: audit.check_checksum(archive, require=False)),
              'missing sidecar tolerated when not required')


def _zip_with_bundle_version(path, version):
    with zipfile.ZipFile(path, 'w') as archive:
        archive.writestr(
            'OpenArchi.app/Contents/Info.plist',
            plistlib.dumps({
                'CFBundleVersion': version,
                'CFBundleShortVersionString': '0.5.0-rc.1',
            }),
        )


def test_audit_fixtures(audit):
    print('\n# audit-package zip fixtures')
    with tempfile.TemporaryDirectory() as directory:
        tmp = Path(directory)
        good = tmp / 'good.zip'
        _zip_with_bundle_version(good, '0.5.42')
        (tmp / (good.name + '.sha256')).write_bytes(b'a' * 64 + b'  good.zip\n')
        check(not raises(lambda: audit.inspect(good)),
              'good package (0.5.42) passes audit')
        bad = tmp / 'bad.zip'
        _zip_with_bundle_version(bad, '0.5.0.42')
        (tmp / (bad.name + '.sha256')).write_bytes(b'a' * 64 + b'  bad.zip\n')
        check(raises(lambda: audit.inspect(bad)),
              'bad package (0.5.0.42) rejected by audit')
        report = tmp / (bad.name + '.audit.json')
        failures = json.loads(report.read_text())['failures'] if report.is_file() else []
        check(len(failures) >= 1,
              f'bad package failure counted in report: {len(failures)}')


def main():
    package = load('oa_package_under_test', 'scripts/package.py')
    audit = load('oa_audit_under_test', 'scripts/audit-package.py')
    test_bundle_version(package)
    test_apple_regex()
    test_sha256(audit)
    test_audit_fixtures(audit)
    print('\nRESULT:', 'ALL PASS' if not _failures else f'{len(_failures)} FAILURE(S)')
    return 0 if not _failures else 1


if __name__ == '__main__':
    sys.exit(main())
