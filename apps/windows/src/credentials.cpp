#include "common.hpp"
#include <wincred.h>

namespace netgo {
// Portable installations with different trust roots must not share credentials.
static std::wstring credentialTarget(const std::string& target) {
    auto scope = sha256(utf8(dataRoot().wstring())).substr(0, 32);
    return wide("NetGo2/" + scope + "/" + target);
}
std::string credentialRead(const std::string& target) {
    PCREDENTIALW c = nullptr;
    if (!CredReadW(credentialTarget(target).c_str(), CRED_TYPE_GENERIC, 0, &c)) {
        if (GetLastError() == ERROR_NOT_FOUND) return {};
        throw Error("credential_read_failed");
    }
    std::unique_ptr<void, decltype(&CredFree)> owner(c, CredFree);
    if (!c->CredentialBlobSize) {
        if (target == "direct-v1/identity") throw Error("direct_identity_corrupt");
        return {};
    }
    return {reinterpret_cast<char*>(c->CredentialBlob), c->CredentialBlobSize};
}
void credentialWrite(const std::string& target, const std::string& value) {
    if (value.size() > CRED_MAX_CREDENTIAL_BLOB_SIZE) throw Error("credential_too_large");
    auto name = credentialTarget(target);
    CREDENTIALW c{};
    c.Type = CRED_TYPE_GENERIC;
    c.TargetName = name.data();
    c.CredentialBlobSize = DWORD(value.size());
    c.CredentialBlob = reinterpret_cast<LPBYTE>(const_cast<char*>(value.data()));
    c.Persist = CRED_PERSIST_LOCAL_MACHINE;
    if (!CredWriteW(&c, 0)) throw Error("credential_write_failed");
}
void credentialDelete(const std::string& target) {
    if (!CredDeleteW(credentialTarget(target).c_str(), CRED_TYPE_GENERIC, 0) && GetLastError() != ERROR_NOT_FOUND)
        throw Error("credential_delete_failed");
}
std::vector<std::string> credentialTargets(const std::string& prefix) {
    const auto base = credentialTarget("");
    const auto filter = base + wide(prefix) + L"*";
    DWORD count = 0;
    PCREDENTIALW* entries = nullptr;
    if (!CredEnumerateW(filter.c_str(), 0, &count, &entries)) {
        if (GetLastError() == ERROR_NOT_FOUND) return {};
        throw Error("credential_read_failed");
    }
    std::unique_ptr<void, decltype(&CredFree)> owner(entries, CredFree);
    std::vector<std::string> result;
    for (DWORD i = 0; i < count; ++i) {
        std::wstring target = entries[i]->TargetName;
        if (entries[i]->Type == CRED_TYPE_GENERIC && target.starts_with(base)) result.push_back(utf8(target.substr(base.size())));
    }
    return result;
}
}
