"""Content-verified build receipts for project-local native dependency outputs."""
import hashlib
import json
from pathlib import Path

RECEIPT = '.netgo-build.json'

def fingerprint(inputs):
    return hashlib.sha256(json.dumps(inputs, sort_keys=True, separators=(',', ':')).encode()).hexdigest()

def digest(path):
    with Path(path).open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()

def reusable(prefix, inputs, outputs):
    prefix = Path(prefix)
    try:
        receipt = json.loads((prefix / RECEIPT).read_text(encoding='utf-8'))
        return (receipt['fingerprint'] == fingerprint(inputs)
                and set(receipt['outputs']) == set(outputs)
                and all((prefix / name).stat().st_size > 0
                        and digest(prefix / name) == receipt['outputs'][name] for name in outputs))
    except (OSError, ValueError, KeyError, TypeError):
        return False

def record(prefix, inputs, outputs):
    prefix = Path(prefix)
    hashes = {}
    for name in outputs:
        path = prefix / name
        if not path.is_file() or path.stat().st_size == 0:
            raise ValueError('Native build output missing or empty: ' + str(path))
        hashes[name] = digest(path)
    receipt = {'fingerprint': fingerprint(inputs), 'inputs': inputs, 'outputs': hashes}
    temporary = prefix / (RECEIPT + '.tmp')
    temporary.write_text(json.dumps(receipt, sort_keys=True, indent=2) + '\n', encoding='utf-8')
    temporary.replace(prefix / RECEIPT)

OPENSSL_OUTPUTS = ('lib/libssl.a', 'lib/libcrypto.a', 'include/openssl/opensslv.h')
