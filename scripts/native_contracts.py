"""Validate JNI declarations and generate compiler-checked C ABI contracts.

The public C headers are the native contract. The deliberately small parser
rejects declarations outside the supported grammar instead of skipping them.
"""
from pathlib import Path
import re

ROOT = Path(__file__).resolve().parents[1]
HEADERS = sorted((ROOT / 'crates/sdk/include').glob('*.h')) + [ROOT / 'apps/apple/Bridge/NetGoApple.h']
GENERATED = ROOT / 'crates/sdk/src/abi_contract.rs'
ABI_CONSTANTS = {
    'NG_REMOTE_CLIENT_ABI': 'crate::remote::callbacks::CLIENT_ABI',
    'NG_REMOTE_HOST_ABI': 'crate::remote::callbacks::HOST_ABI',
    'NG_DIRECT_DEVICE_ABI': 'crate::remote::callbacks::DEVICE_ABI',
    'NG_PLATFORM_ABI': 'crate::platform_options::PLATFORM_ABI',
}
TYPES = {
    'void': 'std::ffi::c_void', 'char': 'std::ffi::c_char', 'size_t': 'usize',
    **{f'{prefix}int{bits}_t': f'{kind}{bits}'
       for prefix, kind in [('', 'i'), ('u', 'u')] for bits in [8, 16, 32, 64]},
    'ng_remote_client_options': 'crate::remote::callbacks::ClientOptions',
    'ng_remote_host_options': 'crate::remote::callbacks::HostOptions',
    'ng_direct_device_options': 'crate::remote::callbacks::DeviceOptions',
    'ng_platform_options': 'crate::platform_options::PlatformOptions',
    'ng_remote_client': 'crate::ViewerHandle', 'ng_remote_host': 'crate::HostHandle',
    'ng_direct_device': 'crate::DeviceHandle', 'ng_direct_identity': 'crate::IdentityHandle',
    'ng_remote_input': 'netgo_core::remote::input::InputQueue',
    'ng_client': 'crate::ios::ClientHandle', 'ng_apple_video': 'crate::apple_video::Video',
    'ng_apple_span': 'crate::apple_video::Span', 'ng_apple_sample': 'crate::apple_video::Sample',
}


def uncomment(text):
    return re.sub(r'/\*.*?\*/|//[^\n]*', '', text, flags=re.S)


def split_args(text):
    """Split C arguments without splitting nested callback parameters."""
    result, start, depth = [], 0, 0
    for index, char in enumerate(text):
        depth += (char == '(') - (char == ')')
        if depth < 0:
            raise ValueError(f'unbalanced declaration: {text}')
        if char == ',' and depth == 0:
            result.append(text[start:index].strip())
            start = index + 1
    if depth:
        raise ValueError(f'unbalanced declaration: {text}')
    if text[start:].strip():
        result.append(text[start:].strip())
    return result


def declaration(text, *, parameter=True):
    """Return (optional name, Rust type), preserving callback and pointer types."""
    text = ' '.join(text.split())
    callback = re.fullmatch(r'(.+?)\(\s*\*(\w*)\s*\)\s*\((.*)\)', text)
    if callback:
        result, name, args = callback.groups()
        return name, f'Option<{function_type(result, args)}>'
    if '[' in text and not parameter:
        raise ValueError(f'inline C arrays require an explicit layout adapter: {text}')
    match = re.fullmatch(r'(const )?(\w+)\s*((?:\*\s*)*)(\w+)?(?:\[\d+\])?', text)
    if not match or match[2] not in TYPES:
        raise ValueError(f'unsupported C declaration: {text}')
    const, base, pointers, name = match.groups()
    if name in ('const', 'volatile', 'restrict'):
        raise ValueError(f'unsupported pointer qualifier: {text}')
    count = pointers.count('*') + ('[' in text)
    if const and not count:
        raise ValueError(f'unsupported const value: {text}')
    value = TYPES[base]
    for index in range(count):
        value = f'*{"const" if const and index == 0 else "mut"} {value}'
    return name or '', value


def function_type(result, arguments):
    args = [] if arguments.strip() in ('', 'void') else [declaration(arg)[1] for arg in split_args(arguments)]
    output = '()' if result.strip() == 'void' else declaration(result)[1]
    return f'unsafe extern "C" fn({", ".join(args)}) -> {output}'


def parse_header(text):
    text = uncomment(text)
    for directive in re.findall(r'^\s*#\s*([^\n]*)', text, flags=re.M):
        if not re.fullmatch(r'(?:ifndef\s+\w+|ifdef\s+__cplusplus|endif|include\s+[<"].*[>"]|define\s+\w+(?:\s+[^\n]+)?)\s*', directive):
            raise ValueError(f'unsupported C preprocessor directive: {directive}')
    text = re.sub(r'^\s*#.*$', '', text, flags=re.M)
    text = re.sub(r'extern\s+"C"\s*\{|^\s*}\s*$', '', text, flags=re.M)
    records = {}

    def record(match):
        name, body, alias = match.groups()
        if name != alias or name not in TYPES:
            raise ValueError(f'unknown C record: {name}')
        if name in records:
            raise ValueError(f'duplicate C record: {name}')
        fields = []
        for field in body.split(';'):
            if not field.strip():
                continue
            parts = split_args(field)
            # A comma-separated field repeats its base type, not its pointers.
            base = re.match(r'\s*((?:const\s+)?\w+)\b', parts[0])[1]
            for index, part in enumerate(parts):
                field_name, value = declaration(part if index == 0 else f'{base} {part}', parameter=False)
                if not field_name:
                    raise ValueError(f'unnamed C field: {field}')
                fields.append((field_name, value))
        records[name] = fields
        return ''

    text = re.sub(r'typedef\s+struct\s+(ng_\w+)\s*\{([^{}]*)}\s*(ng_\w+)\s*;', record, text, flags=re.S)
    text = re.sub(r'typedef\s+struct\s+(ng_\w+)\s+\1\s*;', '', text)
    text = re.sub(r'enum\s*(?:\w+\s*)?\{[^{}]*}\s*;', '', text, flags=re.S)
    functions = {}
    for statement in text.split(';'):
        if not statement.strip():
            continue
        match = re.fullmatch(r'\s*(.+?)\b(ng_\w+)\s*\((.*)\)\s*', statement, flags=re.S)
        if not match:
            raise ValueError(f'unsupported C statement: {statement.strip()}')
        result, name, args = match.groups()
        if name in functions:
            raise ValueError(f'duplicate C declaration: {name}')
        functions[name] = function_type(result, args)
    return records, functions


def availability(name):
    if name.startswith('ng_client_'):
        return '#[cfg(target_os = "ios")]\n'
    return '#[cfg(any(target_os = "ios", test))]\n' if name.startswith('ng_apple_') else ''


def render_contract(headers=HEADERS):
    lines = ['// Generated from public C headers by scripts/native_contracts.py; do not edit.',
             '#![allow(dead_code, non_camel_case_types)]', '']
    exports = set()
    versions = set()
    for header in headers:
        text = header.read_text(encoding='utf-8')
        records, functions = parse_header(text)
        lines.append(f'// {header.relative_to(ROOT).as_posix()}')
        for name, value in re.findall(r'^#define\s+(\w+)\s+(\d+)u?\s*$', text, flags=re.M):
            if name in ABI_CONSTANTS:
                lines.append(f'const _: () = assert!({ABI_CONSTANTS[name]} == {value});')
                versions.add(name)
        for name, fields in records.items():
            actual = TYPES[name]
            # Define each raw callback once for both layout and signature checks.
            for field, value in fields:
                if value.startswith('Option<unsafe extern "C" fn('):
                    lines.append(availability(name) + f'type Expected_{name}_{field} = {value};')
            fields = [(field, f'Expected_{name}_{field}' if value.startswith('Option<unsafe extern "C" fn(') else value)
                      for field, value in fields]
            lines.extend([availability(name) + '#[repr(C)]', f'struct Expected_{name} {{'])
            lines.extend(f'    {field}: {value},' for field, value in fields)
            lines.extend(['}', availability(name) + 'const _: () = {',
                          f'    assert!(std::mem::size_of::<{actual}>() == std::mem::size_of::<Expected_{name}>());',
                          f'    assert!(std::mem::align_of::<{actual}>() == std::mem::align_of::<Expected_{name}>());'])
            lines.extend(f'    assert!(std::mem::offset_of!({actual}, {field}) == std::mem::offset_of!(Expected_{name}, {field}));'
                         for field, _ in fields)
            lines.extend(['};', availability(name) + f'fn fields_{name}(value: &{actual}) {{'])
            lines.extend(f'    let _: &{value} = &value.{field};' for field, value in fields)
            lines.extend(['}', ''])
        for name, signature in functions.items():
            if name in exports:
                raise ValueError(f'duplicate C declaration: {name}')
            exports.add(name)
            module = 'apple_video::' if name.startswith('ng_apple_') else 'ios::' if name.startswith('ng_client_') else ''
            lines.append(availability(name) + f'const _: {signature} = crate::{module}{name};')
        lines.append('')
    if versions != ABI_CONSTANTS.keys():
        raise ValueError(f'ABI version declarations missing: {sorted(ABI_CONSTANTS.keys() - versions)}')
    return '\n'.join(lines), exports


def kotlin_type(value):
    value = value.strip()
    types = {'Long': 'i64', 'Int': 'i32', 'Boolean': 'bool', 'String': 'JString', 'ByteArray': 'JByteArray', 'Unit': '()'}
    if value.endswith('?') and value[:-1] in ('Long', 'Int', 'Boolean', 'Unit'):
        raise ValueError(f'boxed JNI primitive requires explicit adapter: {value}')
    return types.get(value.rstrip('?'), 'JObject')


def kotlin_natives(text):
    """Use actual companion brace ranges, so moving a method changes its symbol."""
    text = uncomment(text)
    package = re.search(r'^package\s+([\w.]+)', text, re.M)[1].replace('.', '_')
    owner = re.search(r'\bclass\s+(\w+)', text)[1]
    masked = re.sub(r'"(?:\\.|[^"\\])*"|\'(?:\\.|[^\'\\])*\'', lambda match: ' ' * len(match[0]), text)
    if len(re.findall(r'\bclass\s+\w+', masked)) != 1:
        raise ValueError('JNI declarations require one top-level Kotlin class per source file')
    companions = []
    for match in re.finditer(r'\bcompanion\s+object\b[^{}]*\{', masked):
        if not re.fullmatch(r'companion\s+object\s*\{', match[0]):
            raise ValueError('named JNI companion requires an explicit native adapter')
        depth, end = 1, match.end()
        while depth and end < len(masked):
            depth += (masked[end] == '{') - (masked[end] == '}')
            end += 1
        if depth:
            raise ValueError('unbalanced Kotlin companion')
        companions.append((match.end(), end))
    methods = {}
    for match in re.finditer(r'\bexternal\s+fun\s+(\w+)\s*\(([^)]*)\)\s*(?::\s*([\w?]+))?', text):
        name, arguments, result = match.groups()
        companion = '_00024Companion' if any(start <= match.start() < end for start, end in companions) else ''
        symbol = f'Java_{package}_{owner}{companion}_{name}'
        args = [kotlin_type(arg.split(':', 1)[1]) for arg in arguments.split(',') if arg.strip()]
        if symbol in methods:
            raise ValueError(f'overloaded JNI declaration needs a mangled signature: {symbol}')
        methods[symbol] = (['EnvUnowned', 'JObject', *args], kotlin_type(result or 'Unit'))
    if len(methods) != len(re.findall(r'\bexternal\s+fun\b', text)):
        raise ValueError('unsupported Kotlin external declaration')
    return methods


def rust_natives(text):
    methods = {}
    pattern = r'#\[unsafe\(no_mangle\)\]\s*(?:pub\s+)?(?:unsafe\s+)?extern "system" fn (Java_\w+)(?:<[^>]+>)?\s*\((.*?)\)\s*(?:->\s*([^{}]+))?\s*\{'
    for match in re.finditer(pattern, text, re.S):
        name, arguments, result = match.groups()
        normalize = lambda value: re.sub(r"\s+|<'\w+>", '', value)
        args = [normalize(arg.split(':', 1)[1]) for arg in arguments.split(',') if arg.strip()]
        if name in methods:
            raise ValueError(f'duplicate JNI export: {name}')
        methods[name] = (args, normalize(result or '()'))
    if len(methods) != len(re.findall(r'\bfn\s+Java_\w+', text)):
        raise ValueError('JNI export must use no_mangle and extern "system"')
    return methods


def check_jni(root=ROOT):
    kotlin, rust = {}, {}
    def merge(destination, additions):
        for name, signature in additions.items():
            if name in destination:
                raise ValueError(f'duplicate native declaration across source files: {name}')
            destination[name] = signature
    for path in (root / 'apps/android/app/src').rglob('*.kt'):
        text = path.read_text(encoding='utf-8')
        if re.search(r'\bexternal\s+fun\b', text):
            merge(kotlin, kotlin_natives(text))
    for path in (root / 'crates/sdk/src/android').rglob('*.rs'):
        merge(rust, rust_natives(path.read_text(encoding='utf-8')))
    errors = []
    for name in sorted(kotlin.keys() | rust.keys()):
        if kotlin.get(name) != rust.get(name):
            errors.append(f'JNI signature mismatch: {name}: Kotlin {kotlin.get(name)}, Rust {rust.get(name)}')
    return errors


if __name__ == '__main__':
    GENERATED.write_text(render_contract()[0], encoding='utf-8', newline='\n')
