#include "netgo_media.h"
#include "host_capture.hpp"
#include "desktop_session.hpp"
#include "media_worker.hpp"
#include "audio.hpp"
#include <algorithm>
#include <cstring>
#include <deque>
#include <memory>
#include <string>
#include <vector>
#define EXPORT extern "C" __declspec(dllexport)
namespace {
netgo::video::MediaRuntime mediaRuntime;
struct Media {
 std::unique_ptr<netgo::video::MediaWorker> worker;
 std::unique_ptr<netgo::video::Codec> decoder;
 std::unique_ptr<netgo::audio::Stream> playback, loopback;
 std::unique_ptr<netgo::capture::DesktopCapture> capture;
 std::unique_ptr<netgo::desktop::HostCapture> host;
 ng_media_frame sink=nullptr;void *sinkContext=nullptr;
 unsigned width=0,height=0,fps=30,caps=0,quality=0,reportedWidth=0,reportedHeight=0;
 std::wstring display;
 std::string textPending;size_t textOffset=0;
 std::deque<std::vector<uint8_t>> audio;
 // The frame sink borrows pixels only until the callback returns.
 std::vector<uint8_t> pixels;
 bool live() const {return netgo::desktop::desktopAvailable();}
 void ensureWorker(){if(!worker)worker=std::make_unique<netgo::video::MediaWorker>(mediaRuntime);}
 void close(){if(host)host->input.release();textPending.clear();textOffset=0;capture.reset();host.reset();decoder.reset();playback.reset();loopback.reset();audio.clear();std::vector<uint8_t>().swap(pixels);worker.reset();}
};
struct DisplayList {
 ng_media_display *out;
 size_t capacity, count;
};
BOOL CALLBACK appendDisplay(HMONITOR monitor, HDC, LPRECT bounds, LPARAM context) {
 auto &list = *reinterpret_cast<DisplayList *>(context);
 if (list.count < list.capacity) {
  list.out[list.count++] = {static_cast<uint64_t>(reinterpret_cast<uintptr_t>(monitor)),
   bounds->left, bounds->top, uint32_t(bounds->right - bounds->left), uint32_t(bounds->bottom - bounds->top)};
 }
 return TRUE;
}
void captureFrame(void *pointer,const netgo::capture::Surface &surface) noexcept {
 auto &media=*static_cast<Media *>(pointer);netgo::desktop::HostCapture::read(media.host.get(),surface);
 media.width=media.host->frame.width;media.height=media.host->frame.height;
}
bool captureNext(Media &media){
 if(!media.live())throw netgo::Error("remote_desktop_unavailable");
 media.host->drain();if(!media.host->ready())return false;
 const auto result=media.capture->next(captureFrame,&media,16);
 if(result==netgo::capture::Result::unavailable){const std::wstring display(media.capture->display_name());media.capture->close();media.host->resetEncoder();if(media.capture->open(display)!=netgo::capture::Result::frame)throw netgo::Error("remote_capture_unavailable");return false;}
 if(result==netgo::capture::Result::timeout){media.host->repeat();return false;}
 if(result!=netgo::capture::Result::frame)throw netgo::Error("remote_capture_unavailable");
 if(!media.host->error.empty())throw netgo::Error(media.host->error);media.host->drain();return true;
}
}
EXPORT void *ng_media_create(){try{return new Media;}catch(...){return nullptr;}}
EXPORT void ng_media_destroy(void *pointer){delete static_cast<Media *>(pointer);}
EXPORT int32_t ng_media_prepare_host(void *pointer,uint32_t caps,int32_t (*active)(void *),void *context,uint32_t *actual){if(!pointer||!actual||!active||!active(context)||!static_cast<Media *>(pointer)->live())return -1;*actual=caps;return 0;}
EXPORT int32_t ng_media_session_active(void *pointer){return pointer&&static_cast<Media *>(pointer)->live()?1:0;}
EXPORT int32_t ng_media_displays(ng_media_display *out, size_t capacity) {
 DisplayList list{out, capacity, 0};
 if (!out || !EnumDisplayMonitors(nullptr, nullptr, appendDisplay, reinterpret_cast<LPARAM>(&list))) return -1;
 return int32_t(list.count);
}
EXPORT int32_t ng_media_configure_host(void *pointer, uint32_t quality, uint64_t display) {
 try {
  if (!pointer || quality > 4) return -1;
  auto &media = *static_cast<Media *>(pointer);
  media.quality = quality;
  if (display) {
   MONITORINFOEXW info{};
   info.cbSize = sizeof(info);
   if (!GetMonitorInfoW(reinterpret_cast<HMONITOR>(uintptr_t(display)), &info)) return -1;
   media.display = info.szDevice;
  }
  return 0;
 } catch (...) { return -1; }
}
EXPORT void ng_media_close(void *pointer){if(pointer)static_cast<Media *>(pointer)->close();}
EXPORT int32_t ng_media_viewer_open(void *pointer,uint32_t width,uint32_t height,uint32_t fps,uint32_t caps,ng_media_frame sink,void *context){try{
 auto &media=*static_cast<Media *>(pointer);media.ensureWorker();media.sink=sink;media.sinkContext=context;media.caps=caps;
 if(!media.decoder||media.width!=width||media.height!=height){media.decoder=std::make_unique<netgo::video::Codec>(mediaRuntime,netgo::video::Codec::Mode::decode,width,height,fps);media.width=width;media.height=height;media.fps=fps;}return 0;
}catch(...){return -1;}}
EXPORT int32_t ng_media_video(void *pointer,const uint8_t *bytes,size_t size,int64_t time){try{
 auto &media=*static_cast<Media *>(pointer);if(!media.decoder)return -1;media.decoder->decode(bytes,size,time,[&](const netgo::video::FrameView &frame){
    if(!media.sink)return;
    netgo::video::nv12_to_bgra(frame,media.pixels);
    media.sink(media.sinkContext,frame.width,frame.height,frame.width*4,media.pixels.data(),media.pixels.size(),1);
 });return 0;
}catch(...){return -1;}}
EXPORT int32_t ng_media_audio(void *pointer,const uint8_t *bytes,size_t size){try{auto &media=*static_cast<Media *>(pointer);if(!media.playback)media.playback=std::make_unique<netgo::audio::Stream>(false);media.playback->play(bytes,size);return 0;}catch(...){return -1;}}
EXPORT int32_t ng_media_host_open(void *pointer,uint32_t caps,uint32_t *width,uint32_t *height,uint32_t *fps){try{
 auto &media=*static_cast<Media *>(pointer);if(!media.live())return -1;media.ensureWorker();media.caps=caps;
 media.width=media.height=0;
 media.host=std::make_unique<netgo::desktop::HostCapture>(mediaRuntime,netgo::remote::selectedProfile(media.quality));media.host->allowed=[&media]{return media.live();};
 media.capture=std::make_unique<netgo::capture::DesktopCapture>();if(media.capture->open(media.display)!=netgo::capture::Result::frame)return -1;
 const auto until=netgo::Clock::now()+std::chrono::seconds(3);while((!media.width||!media.height)&&netgo::Clock::now()<until)captureNext(media);
 if(!media.width||!media.height)return -1;media.fps=media.host->quality.fps;*width=media.width;*height=media.height;*fps=media.fps;media.reportedWidth=media.width;media.reportedHeight=media.height;
 if(caps&4){try{media.loopback=std::make_unique<netgo::audio::Stream>(true);}catch(...){media.loopback.reset();}}return 0;
}catch(...){return -1;}}
EXPORT int32_t ng_media_host_poll(void *pointer,uint32_t *kind,uint8_t *out,size_t capacity,size_t *length){try{
 auto &media=*static_cast<Media *>(pointer);*length=0;if(!media.host||!media.live())return -1;
 if(media.loopback&&media.audio.empty()){for(auto &packet:media.loopback->capture())media.audio.push_back(std::move(packet));}
 if(!media.audio.empty()){auto packet=std::move(media.audio.front());media.audio.pop_front();if(packet.size()>capacity)return -1;std::memcpy(out,packet.data(),packet.size());*kind=10;*length=packet.size();return 0;}
 if(media.host->packets.empty()&&media.host->pacing.due(netgo::Clock::now())){const auto now=netgo::Clock::now();const bool changed=captureNext(media);media.host->pacing.observe(now,changed);}
 if(media.reportedWidth!=media.width||media.reportedHeight!=media.height){const auto text=netgo::Json{{"width",media.width},{"height",media.height},{"fps",media.fps},{"capabilities",media.caps}}.dump();if(text.size()>capacity)return -1;std::memcpy(out,text.data(),text.size());*kind=4;*length=text.size();media.reportedWidth=media.width;media.reportedHeight=media.height;return 0;}
 if(!media.host->packets.empty()){auto packet=std::move(media.host->packets.front());media.host->packets.pop_front();if(packet.body.size()>capacity)return -1;std::memcpy(out,packet.body.data(),packet.body.size());*kind=5;*length=packet.body.size();}return 0;
}catch(...){return -1;}}
EXPORT int32_t ng_media_keyframe(void *pointer){if(!pointer)return -1;auto &media=*static_cast<Media *>(pointer);if(media.host)media.host->keyframeRequested=true;return 0;}
EXPORT int32_t ng_media_input(void *pointer,const char *json,size_t length,int32_t (*active)(void *),void *context){try{
 auto &media=*static_cast<Media *>(pointer);auto event=netgo::Json::parse(json,json+length);if(event.value("type","")=="release"){if(media.host)media.host->input.release();media.textPending.clear();media.textOffset=0;return 0;}
 if(!media.host||!media.live()||!active||!active(context))return 3;
 if(event.value("type","")=="text"){
  const auto text=event.at("text").get<std::string>();if(media.textPending!=text){media.textPending=text;media.textOffset=0;}
  unsigned count=0;while(media.textOffset<text.size()&&count++<16){if(!active(context)||!media.live()){media.host->input.release();media.textPending.clear();return 3;}
   const auto first=static_cast<unsigned char>(text[media.textOffset]);size_t size=first<0x80?1:first<0xe0?2:first<0xf0?3:4;if(media.textOffset+size>text.size())return 3;
   media.host->input.apply({{"type","text"},{"text",text.substr(media.textOffset,size)}});media.textOffset+=size;
  }if(media.textOffset<text.size())return 2;media.textPending.clear();media.textOffset=0;return 0;
 }
 media.host->input.apply(event);if(!active(context)){media.host->input.release();return 3;}return 0;
}catch(...){return -1;}}
EXPORT int32_t ng_media_clipboard(void *,int32_t get,const char *text,size_t size,char *output,size_t capacity,size_t *length,int32_t (*active)(void *),void *context){
 if(!active||!active(context)||!OpenClipboard(nullptr))return -1;int32_t result=-1;
 try{*length=0;if(get){auto handle=GetClipboardData(CF_UNICODETEXT);auto data=handle?static_cast<const wchar_t *>(GlobalLock(handle)):nullptr;if(data){auto value=netgo::utf8(data);GlobalUnlock(handle);if(value.size()<=capacity&&active(context)){std::memcpy(output,value.data(),value.size());*length=value.size();result=0;}}}
 else{auto value=netgo::wide(std::string(text,size));auto handle=GlobalAlloc(GMEM_MOVEABLE,(value.size()+1)*sizeof(wchar_t));auto data=handle?static_cast<wchar_t *>(GlobalLock(handle)):nullptr;if(data){std::memcpy(data,value.c_str(),(value.size()+1)*sizeof(wchar_t));GlobalUnlock(handle);if(active(context)&&EmptyClipboard()&&SetClipboardData(CF_UNICODETEXT,handle))result=0;else GlobalFree(handle);}}
 }catch(...){}CloseClipboard();return result;
}
