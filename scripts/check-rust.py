"""Check source links and enforce the zero-Go runtime/build boundary."""
import ast
import json
from pathlib import Path
import re
import subprocess
ROOT=Path(__file__).resolve().parents[1]
def check_routes(errors):
    source = (ROOT / 'crates/service/src/http.rs').read_text(encoding='utf-8')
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
    if errors:raise SystemExit('\n'.join(errors))
    print('Rust source, configuration and zero-Go boundary checks passed')
if __name__=='__main__':main()
