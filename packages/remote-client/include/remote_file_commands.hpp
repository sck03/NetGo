#pragma once
#include "remote_files.hpp"
#include <stdexcept>

namespace netgo::remote {
// Filesystem handles are opened lazily on the owning worker, never on the
// capture thread. Cancellation and final publication use the same authority.
class FileCommands {
    std::string directory_;
    std::unique_ptr<Files> files_;
public:
    explicit FileCommands(std::string directory) : directory_(std::move(directory)) {}
    void cancel() noexcept { if (files_) files_->cancel(); }
    nlohmann::json execute(const nlohmann::json& req, const std::function<bool()>& allowed) {
        const auto action = req.at("action").get<std::string>();
        if (action == "file.cancel") { cancel(); return {{"done", true}}; }
        if (directory_.empty()) throw std::runtime_error("remote_files_unavailable");
        if (!files_) files_ = std::make_unique<Files>(utf8_path(directory_));
        if (!allowed()) throw std::runtime_error("remote_command_forbidden");
        if (action == "file.list") return {{"files", files_->list()}};
        if (action == "file.begin") return {{"token", files_->begin(req.at("name"), req.at("size"))}, {"offset", 0}};
        if (action == "file.write") return {{"offset", files_->write(req.at("token"), req.at("offset"), decode64(req.at("data"), file_chunk))}};
        if (action == "file.commit") { files_->commit(req.at("token"), req.at("sha256"), allowed); return {{"done", true}}; }
        if (action == "file.open") return files_->open(req.at("name"));
        if (action == "file.read") return files_->read(req.at("token"), req.at("offset"));
        throw std::runtime_error("remote_invalid_command");
    }
};
}
