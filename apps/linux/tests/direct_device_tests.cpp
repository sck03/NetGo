#include "direct_device.hpp"
#include <array>
#include <cstdlib>
#include <fstream>
#include <iostream>
#include <stdexcept>
#include <sys/stat.h>
#include <unistd.h>
namespace {
void check(bool value) { if (!value) throw std::runtime_error("Linux device storage assertion failed"); }
template<class Work> void refused(Work work) { try { work(); } catch (const std::exception &) { return; } throw std::runtime_error("unsafe storage accepted"); }
std::string bytes(const std::filesystem::path &path) { std::ifstream in(path, std::ios::binary);return {std::istreambuf_iterator<char>(in), {}}; }
void write(const std::filesystem::path &path, const std::string &value) { std::ofstream out(path, std::ios::binary);out.write(value.data(), value.size());out.close();check(chmod(path.c_str(), 0600)==0); }
}
int main() {
    try {
        const auto *base=std::getenv("NETGO_TEST_DATA_ROOT");check(base && std::filesystem::path(base).is_absolute());
        const auto root=std::filesystem::path(base)/("storage-"+std::to_string(getpid()));
        check(!std::filesystem::exists(root));
        std::string code;
        { netgo::desktop_linux::DirectDevice device(root);code=device.snapshot().at("host"); }
        auto seed=bytes(root/"identity.bin");check(seed.size()==32);
        struct stat info{};check(stat((root/"identity.bin").c_str(),&info)==0 && (info.st_mode&0777)==0600);
        check(stat(root.c_str(),&info)==0 && (info.st_mode&0777)==0700);
        { netgo::desktop_linux::DirectDevice device(root);check(device.snapshot().at("host")==code);
          std::array<uint8_t,32> fixture{};fixture.fill(21);auto *peer=ng_direct_identity_create(fixture.data(),fixture.size());
          const std::string peerCode=ng_direct_public_code(peer);ng_direct_identity_destroy(peer);
          check(ng_direct_device_remember(device.policy(),peerCode.c_str(),3,7)==0);
          check(ng_direct_device_permits(device.policy(),peerCode.c_str(),1,nullptr)==1);
          check(ng_direct_device_permits(device.policy(),peerCode.c_str(),5,nullptr)==0); }
        { netgo::desktop_linux::DirectDevice device(root);check(device.snapshot().at("devices").size()==1); }
        check(chmod((root/"identity.bin").c_str(),0644)==0);refused([&]{netgo::desktop_linux::DirectDevice device(root);});
        check(chmod((root/"identity.bin").c_str(),0600)==0);
        std::filesystem::create_hard_link(root/"identity.bin",root/"another-link");refused([&]{netgo::desktop_linux::DirectDevice device(root);});
        std::filesystem::remove(root/"another-link");
        write(root/"identity.bin","broken");refused([&]{netgo::desktop_linux::DirectDevice device(root);});check(bytes(root/"identity.bin")=="broken");
        write(root/"identity.bin",seed);
        const auto grants=bytes(root/"trusted-devices.json");write(root/"trusted-devices.json","{");
        refused([&]{netgo::desktop_linux::DirectDevice device(root);});write(root/"trusted-devices.json",grants);
        std::filesystem::rename(root/"identity.bin",root/"original.bin");
        std::filesystem::create_symlink(root/"original.bin",root/"identity.bin");refused([&]{netgo::desktop_linux::DirectDevice device(root);});
        std::filesystem::remove(root/"identity.bin");std::filesystem::rename(root/"original.bin",root/"identity.bin");
        std::filesystem::remove_all(root);
        std::cout<<"Linux persistent identity and protected storage passed\n";return 0;
    } catch(const std::exception &e) {std::cerr<<e.what()<<'\n';return 1;}
}
