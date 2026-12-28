#include "netgo_media.h"
#include "host.hpp"
#include "audio.hpp"
#include <gtk/gtk.h>
#include <memory>
#include <cstring>
#include <string>
#include <thread>
#include <chrono>
#include <cstdlib>
namespace {
struct Media {
 std::unique_ptr<netgo::desktop_linux::HostPlatform> host;
 std::unique_ptr<netgo::desktop_linux::Decoder> decoder;
 std::unique_ptr<netgo::desktop_linux::AudioPlayer> audio;
 ng_media_frame sink=nullptr;void *context=nullptr;
 GdkDisplay *display=nullptr;
 uint32_t quality=0;
 uint64_t selected=0;
 ~Media(){if(host)host->close();if(display)g_object_unref(display);}
};
}
extern "C" void *ng_media_create(){try{return new Media;}catch(...){return nullptr;}}
extern "C" void ng_media_destroy(void *pointer){delete static_cast<Media *>(pointer);}
extern "C" int32_t ng_media_session_active(void *pointer){if(!pointer)return 0;const auto session=std::getenv("XDG_SESSION_ID");if(!session||!*session)return 0;GError *error=nullptr;auto bus=g_bus_get_sync(G_BUS_TYPE_SYSTEM,nullptr,&error);if(!bus){if(error)g_error_free(error);return 0;}auto reply=g_dbus_connection_call_sync(bus,"org.freedesktop.login1","/org/freedesktop/login1","org.freedesktop.login1.Manager","GetSession",g_variant_new("(s)",session),G_VARIANT_TYPE("(o)"),G_DBUS_CALL_FLAGS_NONE,500,nullptr,&error);bool active=false;if(reply){const char *path=nullptr;g_variant_get(reply,"(&o)",&path);auto props=g_dbus_connection_call_sync(bus,"org.freedesktop.login1",path,"org.freedesktop.DBus.Properties","GetAll",g_variant_new("(s)","org.freedesktop.login1.Session"),G_VARIANT_TYPE("(a{sv})"),G_DBUS_CALL_FLAGS_NONE,500,nullptr,&error);if(props){GVariant *values=nullptr;g_variant_get(props,"(@a{sv})",&values);gboolean running=false,locked=true;g_variant_lookup(values,"Active","b",&running);g_variant_lookup(values,"LockedHint","b",&locked);active=running&&!locked;g_variant_unref(values);g_variant_unref(props);}g_variant_unref(reply);}if(error)g_error_free(error);g_object_unref(bus);return active?1:0;}
extern "C" int32_t ng_media_prepare_host(void *pointer,uint32_t caps,int32_t (*active)(void *),void *context,uint32_t *actual){try{
 auto &media=*static_cast<Media *>(pointer);media.host=std::make_unique<netgo::desktop_linux::HostPlatform>(media.quality,media.selected);
 *actual=media.host->prepare(caps,{},false,[active,context]{return active&&active(context);});return (*actual&1)?0:-1;
}catch(...){return -1;}}
extern "C" int32_t ng_media_host_open(void *pointer,uint32_t caps,uint32_t *width,uint32_t *height,uint32_t *fps){try{
 auto &media=*static_cast<Media *>(pointer);if(!media.host)return -1;media.host->open(caps,*width,*height,*fps);return 0;
}catch(...){return -1;}}
extern "C" int32_t ng_media_host_poll(void *pointer,uint32_t *kind,uint8_t *out,size_t capacity,size_t *length){try{auto &media=*static_cast<Media *>(pointer);*kind=5;*length=0;return media.host&&media.host->poll(out,capacity,*length)?0:media.host?0:-1;}catch(...){return -1;}}
extern "C" int32_t ng_media_viewer_open(void *pointer,uint32_t,uint32_t,uint32_t,uint32_t,ng_media_frame sink,void *context){try{auto &media=*static_cast<Media *>(pointer);media.decoder=std::make_unique<netgo::desktop_linux::Decoder>();media.sink=sink;media.context=context;return 0;}catch(...){return -1;}}
extern "C" int32_t ng_media_video(void *pointer,const uint8_t *bytes,size_t length,int64_t){try{auto &media=*static_cast<Media *>(pointer);if(!media.decoder)return -1;media.decoder->decode(bytes,length,[&](netgo::desktop_linux::Frame frame){if(media.sink)media.sink(media.context,frame.width,frame.height,frame.width*4,frame.bgra->data(),frame.bgra->size(),1);});return 0;}catch(...){return -1;}}
extern "C" int32_t ng_media_audio(void *pointer,const uint8_t *bytes,size_t length){try{auto &media=*static_cast<Media *>(pointer);if(!media.audio)media.audio=std::make_unique<netgo::desktop_linux::AudioPlayer>();return media.audio->push(bytes,length)?0:-1;}catch(...){return -1;}}
extern "C" int32_t ng_media_keyframe(void *pointer){auto &media=*static_cast<Media *>(pointer);if(media.host)media.host->requestKeyframe();return 0;}
extern "C" int32_t ng_media_configure_host(void *pointer,uint32_t quality,uint64_t selected) {
 if(!pointer || quality>4) return -1;
 auto &media=*static_cast<Media *>(pointer);
 media.quality=quality;
 media.selected=selected;
 return 0;
}
extern "C" int32_t ng_media_input(void *pointer,const char *text,size_t length,int32_t (*active)(void *),void *context){try{auto &media=*static_cast<Media *>(pointer);if(!media.host)return -1;return media.host->input(netgo::desktop_linux::Json::parse(text,text+length),[active,context]{return active&&active(context);});}catch(...){return -1;}}
extern "C" void ng_media_close(void *pointer){if(pointer){auto &media=*static_cast<Media *>(pointer);if(media.host)media.host->close();media.host.reset();media.decoder.reset();media.audio.reset();}}
extern "C" int32_t ng_media_clipboard(void *pointer,int32_t get,const char *text,size_t length,char *out,size_t capacity,size_t *size,int32_t (*active)(void *),void *context){try{
 if(!active||!active(context))return -1;auto &media=*static_cast<Media *>(pointer);*size=0;
 if(!media.display)media.display=gdk_display_open(nullptr);if(!media.display)return -1;auto clipboard=gdk_display_get_clipboard(media.display);
 if(!get){std::string value(text,length);gdk_clipboard_set_text(clipboard,value.c_str());return active(context)?0:-1;}
 struct Read {bool done=false;char *text=nullptr;GError *error=nullptr;~Read(){if(text)g_free(text);if(error)g_error_free(error);}};auto result=std::make_shared<Read>();
 auto main=g_main_context_new();g_main_context_push_thread_default(main);
 auto cancel=g_cancellable_new();gdk_clipboard_read_text_async(clipboard,cancel,[](GObject *object,GAsyncResult *async,void *pointer){std::unique_ptr<std::shared_ptr<Read>> owned(static_cast<std::shared_ptr<Read> *>(pointer));auto &read=**owned;read.text=gdk_clipboard_read_text_finish(GDK_CLIPBOARD(object),async,&read.error);read.done=true;},new std::shared_ptr<Read>(result));
 // The callback context is retained until it completes, including cancellation.
 const auto started=std::chrono::steady_clock::now();while(!result->done){while(g_main_context_iteration(main,FALSE)){}if(!active(context)||std::chrono::steady_clock::now()-started>std::chrono::seconds(3)){g_cancellable_cancel(cancel);}if(std::chrono::steady_clock::now()-started>std::chrono::seconds(4))break;std::this_thread::sleep_for(std::chrono::milliseconds(5));}g_object_unref(cancel);
 g_main_context_pop_thread_default(main);g_main_context_unref(main);
 bool ok=result->done&&!result->error&&result->text&&active(context);if(ok){const auto length=std::strlen(result->text);ok=length<=capacity;if(ok){std::memcpy(out,result->text,length);*size=length;}}return ok?0:-1;
}catch(...){return -1;}}
