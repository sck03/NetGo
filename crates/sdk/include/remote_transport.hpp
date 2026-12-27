#pragma once
#include <cstdint>
#include <vector>
// Native capture returns packets; Rust owns framing, authorization and TLS.
namespace netgo::remote {
enum class Kind : std::uint32_t {hello=1,challenge,proof,accepted,video,input,renew,close,ping,audio,command,response,input_result,input_release,keyframe_request,video_fragment};
struct Message {Kind kind{};std::vector<std::uint8_t> body;};
}
