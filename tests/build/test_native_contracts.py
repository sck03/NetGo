"""The native checker must reject drift that symbol-name checks cannot see."""
import importlib.util
from pathlib import Path
import unittest

ROOT = Path(__file__).resolve().parents[2]
SPEC = importlib.util.spec_from_file_location('native_contracts', ROOT / 'scripts/native_contracts.py')
contracts = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(contracts)


class NativeContractsTest(unittest.TestCase):
    def test_const_pointers_widths_and_nested_callbacks_are_preserved(self):
        _, functions = contracts.parse_header('''
            int32_t ng_test(const uint8_t *data, uint64_t generation,
                int32_t (*active)(void *context), void *context);
        ''')
        self.assertEqual(functions['ng_test'], 'unsafe extern "C" fn(*const u8, u64, Option<unsafe extern "C" fn(*mut std::ffi::c_void) -> i32>, *mut std::ffi::c_void) -> i32')
        self.assertNotEqual(functions, contracts.parse_header('int32_t ng_test(uint8_t *, uint32_t, void *, void *);')[1])

    def test_records_keep_field_order_and_expand_declarations(self):
        records, _ = contracts.parse_header('''
            typedef struct ng_apple_span { const uint8_t *data; size_t size; } ng_apple_span;
            typedef struct ng_remote_client_options {
                uint32_t struct_size, abi_version;
                const char *site_id, *host_id;
                int32_t (*sign)(void *, const uint8_t *, size_t, uint8_t signature[64]);
            } ng_remote_client_options;
        ''')
        fields = records['ng_remote_client_options']
        self.assertEqual([field[0] for field in fields], ['struct_size', 'abi_version', 'site_id', 'host_id', 'sign'])
        self.assertEqual(fields[3][1], '*const std::ffi::c_char')
        self.assertIn('*mut u8', fields[-1][1])

    def test_unsupported_header_declarations_fail(self):
        for source in ['long ng_bad(void);', 'int32_t ng_bad(uint8_t **const);', 'typedef unsigned int ng_unknown;',
                       '#pragma pack(1)\nint32_t ng_bad(void);',
                       'typedef struct ng_apple_span { uint8_t data[64]; } ng_apple_span;']:
            with self.subTest(source=source), self.assertRaises(ValueError):
                contracts.parse_header(source)

    def test_jni_parameters_return_and_companion_scope_are_checked(self):
        kotlin = '''package org.netgo.runtime
            class Client {
                external fun executeNative(handle: Long, input: ByteArray): String
                companion object { external fun createNative(root: String): Long }
            }'''
        actual = contracts.kotlin_natives(kotlin)
        self.assertEqual(actual['Java_org_netgo_runtime_Client_executeNative'], (['EnvUnowned', 'JObject', 'i64', 'JByteArray'], 'JString'))
        self.assertIn('Java_org_netgo_runtime_Client_00024Companion_createNative', actual)
        rust = '''#[unsafe(no_mangle)]
            extern "system" fn Java_org_netgo_runtime_Client_executeNative<'a>(
                mut env: EnvUnowned<'a>, _: JObject, handle: i64, input: JByteArray,
            ) -> JString<'a> { todo!() }'''
        self.assertEqual(contracts.rust_natives(rust)['Java_org_netgo_runtime_Client_executeNative'], actual['Java_org_netgo_runtime_Client_executeNative'])
        self.assertNotEqual(contracts.rust_natives(rust.replace('handle: i64', 'handle: i32'))['Java_org_netgo_runtime_Client_executeNative'], actual['Java_org_netgo_runtime_Client_executeNative'])
        self.assertNotEqual(contracts.rust_natives(rust.replace('-> JString', '-> JByteArray'))['Java_org_netgo_runtime_Client_executeNative'], actual['Java_org_netgo_runtime_Client_executeNative'])

    def test_unsupported_or_overloaded_jni_declarations_fail(self):
        for source in ['package x\nclass Test { external fun bad(value: Long?) }',
                       'package x\nclass Test { external fun bad(value: Long)\nexternal fun bad(value: Int) }']:
            with self.subTest(source=source), self.assertRaises(ValueError):
                contracts.kotlin_natives(source)
        with self.assertRaises(ValueError):
            contracts.rust_natives('extern "C" fn Java_x_Test_bad() {}')

    def test_generated_assertions_cover_layout_and_fields(self):
        source, exports = contracts.render_contract()
        self.assertIn('std::mem::offset_of!(crate::remote::callbacks::HostOptions, input)', source)
        for header in contracts.HEADERS:
            records, _ = contracts.parse_header(header.read_text(encoding='utf-8'))
            for name, fields in records.items():
                for field, signature in fields:
                    if signature.startswith('Option<unsafe extern "C" fn('):
                        alias = f'Expected_{name}_{field}'
                        self.assertIn(f'type {alias} = {signature};', source)
                        self.assertIn(f'    {field}: {alias},', source)
                        self.assertIn(f'let _: &{alias} = &value.{field};', source)
        self.assertIn('ng_client_request', exports)
        self.assertEqual(source, contracts.GENERATED.read_text(encoding='utf-8'))
        self.assertEqual(contracts.check_jni(), [])


if __name__ == '__main__':
    unittest.main()
