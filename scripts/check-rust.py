"""Check source links and enforce the zero-Go runtime/build boundary."""
import ast
import json
from pathlib import Path
import re
import subprocess
ROOT=Path(__file__).resolve().parents[1]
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
    if errors:raise SystemExit('\n'.join(errors))
    print('Rust source, configuration and zero-Go boundary checks passed')
if __name__=='__main__':main()
