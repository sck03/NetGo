#pragma once
#include <winsock2.h>
#include <ws2tcpip.h>
#include <windows.h>
#include <nlohmann/json.hpp>
#include <chrono>
#include <stdexcept>
#include <string>
namespace netgo {
using Json=nlohmann::json;
using Clock=std::chrono::steady_clock;
using Error=std::runtime_error;
inline std::wstring wide(const std::string &value){const int count=MultiByteToWideChar(CP_UTF8,MB_ERR_INVALID_CHARS,value.data(),int(value.size()),nullptr,0);if(count<=0&&!value.empty())throw Error("invalid_utf8");std::wstring result(size_t(count),L'\0');if(count)MultiByteToWideChar(CP_UTF8,MB_ERR_INVALID_CHARS,value.data(),int(value.size()),result.data(),count);return result;}
inline std::string utf8(const std::wstring &value){const int count=WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,value.data(),int(value.size()),nullptr,0,nullptr,nullptr);if(count<=0&&!value.empty())throw Error("invalid_utf16");std::string result(size_t(count),'\0');if(count)WideCharToMultiByte(CP_UTF8,WC_ERR_INVALID_CHARS,value.data(),int(value.size()),result.data(),count,nullptr,nullptr);return result;}
}
