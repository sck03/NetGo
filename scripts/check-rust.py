"""Check source links and enforce the zero-Go runtime/build boundary."""
import ast
import json
from pathlib import Path
import re
import subprocess
ROOT=Path(__file__).resolve().parents[1]


def check_sdk_exports(errors):
    """Keep native entry point declarations in sync with Rust's public C symbols."""
    declarations = set()
    for header in (ROOT / 'crates/sdk/include').glob('*.h'):
        text = re.sub(r'/\*.*?\*/|//[^\n]*', '', header.read_text(encoding='utf-8'), flags=re.S)
        declarations.update(re.findall(r'\b(ng_\w+)\s*\(', text))
    exports = set()
    for folder in ('crates/sdk/src', 'crates/core/src/remote'):
        for path in (ROOT / folder).rglob('*.rs'):
            text = path.read_text(encoding='utf-8')
            exports.update(re.findall(
                r'#\[unsafe\(no_mangle\)\]\s+pub (?:unsafe )?extern "C" fn (ng_\w+)\s*\(', text))
    for name in sorted(declarations - exports):
        errors.append(f'SDK declaration without Rust export: {name}')
    for name in sorted(exports - declarations):
        errors.append(f'Rust export without SDK declaration: {name}')


def check_routes(errors):
    source = (ROOT / 'crates/service/src/http/routes.rs').read_text(encoding='utf-8')
    routes = set()
    for method, segments in re.findall(r'\("(GET|POST|PUT|DELETE)",\s*\[([^\]]+)\]\)', source):
        parts = [part.strip().strip('"') for part in segments.split(',')]
        routes.add(method + ' /netgo/v3/' + '/'.join('{id}' if part == 'id' else part for part in parts))
    contract = json.loads((ROOT / 'tests/contracts/admin-routes.json').read_text(encoding='utf-8'))
    expected = {entry['route'].split('?', 1)[0] for entry in contract.values()}
    for route in sorted(expected - routes):
        errors.append(f'Admin client route missing from Rust dispatcher: {route}')
    for route in sorted(routes - expected):
        if '/netgo/v3/admin/' in route:
            errors.append(f'Rust admin route missing from UI contract: {route}')


def main():
    files=subprocess.check_output(['git','ls-files','--cached','--others','--exclude-standard'],cwd=ROOT,text=True).splitlines()
    files=[ROOT/file for file in files if (ROOT/file).exists()]
    errors=[]
    for path in files:
        if path.suffix=='.go' or path.name in ('go.mod','go.sum'):errors.append(f'Legacy Go source: {path.relative_to(ROOT)}')
        if path.suffix=='.py':
            try:ast.parse(path.read_text(encoding='utf-8-sig'),filename=str(path))
            except SyntaxError as error:errors.append(str(error))
        if path.suffix=='.json':
            try:json.loads(path.read_text(encoding='utf-8-sig'))
            except json.JSONDecodeError as error:errors.append(f'{path}: {error}')
        if path.suffix in ('.yml','.yaml','.sh','.ps1','.py') and path!=Path(__file__).resolve():
            text=path.read_text(encoding='utf-8-sig')
            if re.search(r'actions/setup-go|\bgo (?:build|test|install|generate|mod)\b|gomobile|netbird-server',text):errors.append(f'Legacy build/runtime dependency: {path.relative_to(ROOT)}')
    check_routes(errors)
    check_sdk_exports(errors)
    if errors:raise SystemExit('\n'.join(errors))
    print('Rust source, configuration, SDK exports, admin routes and zero-Go checks passed')
if __name__=='__main__':main()
