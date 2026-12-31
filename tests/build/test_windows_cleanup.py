"""Verify Windows cleanup ownership while unrelated Rust builds keep running."""
import json
import os
from pathlib import Path
import shutil
import subprocess
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
FOREIGN = Path(ROOT.anchor) / 'Other Project' / 'target'
POWERSHELL = shutil.which('pwsh') or shutil.which('powershell')


def process(pid, parent, name, command):
    return dict(ProcessId=pid, ParentProcessId=parent, Name=name,
                ExecutablePath='', CommandLine=command)


@unittest.skipUnless(os.name == 'nt' and POWERSHELL, 'Windows cleanup process guard')
class WorkspaceCleanup(unittest.TestCase):
    def setUp(self):
        for name in ('tests/cleanup-guards', 'toolchain/cleanup-guards'):
            (ROOT / '.cache' / name).mkdir(parents=True, exist_ok=True)
        temporary = tempfile.TemporaryDirectory(dir=ROOT / '.cache/tests/cleanup-guards')
        self.folder = Path(temporary.name).resolve()
        self.assertTrue(self.folder.is_relative_to(ROOT))
        self.addCleanup(temporary.cleanup)
        self.target = (ROOT / '.cache/toolchain/cleanup-guards' / self.folder.name).resolve()
        self.assertTrue(self.target.is_relative_to(ROOT))
        self.target.mkdir()
        self.marker = self.target / 'generated.txt'
        self.marker.write_text('generated fixture', encoding='utf-8')
        self.addCleanup(lambda: shutil.rmtree(self.target) if self.target.exists() else None)

    def cleanup(self, processes, *, allowed):
        fixture = self.folder / 'processes.json'
        fixture.write_text(json.dumps(processes), encoding='utf-8')
        result = subprocess.run(
            [POWERSHELL, '-NoProfile', '-Command', r'''
$ErrorActionPreference='Stop'
. ./scripts/project-environment.ps1
$taskMockProcesses=@(ConvertFrom-Json ([IO.File]::ReadAllText($env:NETGO_CLEANUP_TEST_PROCESSES)))
function Get-CimInstance { $taskMockProcesses }
& ./scripts/clean-workspace.ps1 -AuditName cleanup-guard-tests -ReviewedPaths $env:NETGO_CLEANUP_TEST_TARGET
$taskPlan=@(ConvertFrom-Json ([IO.File]::ReadAllText('.cache/cleanup/cleanup-guard-tests/cleanup-plan.json')))
if($taskPlan.Count -ne 1 -or $taskPlan[0].Path -ne $env:NETGO_CLEANUP_TEST_ABSOLUTE){throw 'Unexpected dry-run scope'}
& ./scripts/clean-workspace.ps1 -AuditName cleanup-guard-tests -ReviewedPaths $env:NETGO_CLEANUP_TEST_TARGET -Apply
'''], cwd=ROOT, capture_output=True, text=True, encoding='utf-8', errors='replace',
            env={**os.environ, 'NETGO_CLEANUP_TEST_PROCESSES': str(fixture),
                 'NETGO_CLEANUP_TEST_TARGET': self.target.relative_to(ROOT).as_posix(),
                 'NETGO_CLEANUP_TEST_ABSOLUTE': str(self.target)})
        if allowed:
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertFalse(self.target.exists())
        else:
            self.assertNotEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertIn('In use:', result.stderr)
            self.assertEqual(self.marker.read_text(encoding='utf-8'), 'generated fixture')

    def test_foreign_compiler_and_its_cargo_parents_do_not_block_cleanup(self):
        self.cleanup([
            process(90001, 0, 'cargo.exe', 'cargo test --locked'),
            process(90002, 90001, 'cargo.exe', 'cargo test --locked'),
            process(90003, 90002, 'rustc.exe', f'rustc --out-dir "{FOREIGN}/debug"'),
        ], allowed=True)

    def test_owned_compiler_protects_its_cargo_parents(self):
        self.cleanup([
            process(90001, 0, 'cargo.exe', 'cargo build'),
            process(90002, 90001, 'rustc.exe', f'rustc --out-dir "{self.target}/out"'),
        ], allowed=False)

    def test_unknown_rust_builder_remains_protected(self):
        for name in ('cargo.exe', 'rustc.exe', 'rustup.exe'):
            with self.subTest(name=name):
                self.cleanup([process(90001, 0, name, name)], allowed=False)

    def test_relative_output_does_not_prove_foreign_ownership(self):
        self.cleanup([process(90001, 0, 'rustc.exe', 'rustc --out-dir target/debug')], allowed=False)

    def test_output_path_alias_cannot_bypass_project_ownership(self):
        alias = ROOT.parent / 'foreign' / '..' / ROOT.name / self.target.relative_to(ROOT)
        self.cleanup([process(90001, 0, 'rustc.exe', f'rustc --out-dir "{alias}"')], allowed=False)

    def test_foreign_output_cannot_hide_project_sources(self):
        self.cleanup([process(90001, 0, 'rustc.exe',
                             f'rustc "{ROOT}/crates/core/src/lib.rs" --out-dir "{FOREIGN}"')],
                     allowed=False)

    def test_mixed_build_tree_keeps_the_owned_branch_protected(self):
        self.cleanup([
            process(90001, 0, 'cargo.exe', 'cargo build'),
            process(90002, 90001, 'rustc.exe', f'rustc --out-dir "{FOREIGN}"'),
            process(90003, 90001, 'rustc.exe', f'rustc --out-dir "{self.target}/out"'),
        ], allowed=False)

    def test_test_executable_still_blocks_its_own_output_directory(self):
        self.cleanup([process(90001, 0, 'arbitrary-test.exe', f'"{self.target}/probe.exe"')],
                     allowed=False)


if __name__ == '__main__':
    unittest.main()
