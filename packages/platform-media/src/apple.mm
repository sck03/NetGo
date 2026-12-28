#include "netgo_media.h"
#include "HostMedia.h"
#import <AppKit/AppKit.h>
#import <AVFoundation/AVFoundation.h>
#import <VideoToolbox/VideoToolbox.h>
#include <atomic>
#include <memory>
#include <vector>
#include <cstring>
namespace {
struct AudioState {std::atomic_uint pending{0};};
struct Media {
 void *host=nullptr;
 uint32_t quality=0, display=0;
 VTDecompressionSessionRef decoder=nullptr;
 CMVideoFormatDescriptionRef format=nullptr;
 std::vector<uint8_t> sps,pps;
 ng_media_frame sink=nullptr;void *context=nullptr;
 AVAudioEngine *engine=nil;AVAudioPlayerNode *node=nil;
 std::shared_ptr<AudioState> audio=std::make_shared<AudioState>();
 void close(){if(host){ng_apple_host_media_destroy(host);host=nullptr;}if(decoder){VTDecompressionSessionWaitForAsynchronousFrames(decoder);VTDecompressionSessionInvalidate(decoder);CFRelease(decoder);decoder=nullptr;}if(format){CFRelease(format);format=nullptr;}sps.clear();pps.clear();[node stop];[engine stop];node=nil;engine=nil;}
 ~Media(){close();}
};
void decoded(void *pointer,void *,OSStatus status,VTDecodeInfoFlags,CVImageBufferRef image,CMTime,CMTime){
 auto &media=*static_cast<Media *>(pointer);if(status!=noErr||!image||!media.sink)return;
 CVPixelBufferLockBaseAddress(image,kCVPixelBufferLock_ReadOnly);
 const auto width=CVPixelBufferGetWidth(image),height=CVPixelBufferGetHeight(image),stride=CVPixelBufferGetBytesPerRow(image);
 auto bytes=static_cast<const uint8_t *>(CVPixelBufferGetBaseAddress(image));
 if(bytes&&width<=8192&&height<=8192)media.sink(media.context,uint32_t(width),uint32_t(height),uint32_t(stride),bytes,stride*height,1);
 CVPixelBufferUnlockBaseAddress(image,kCVPixelBufferLock_ReadOnly);
}
bool format(Media &media){
 if(media.sps.empty()||media.pps.empty())return false;if(media.format)return true;
 const uint8_t *parameters[]={media.sps.data(),media.pps.data()};size_t sizes[]={media.sps.size(),media.pps.size()};
 if(CMVideoFormatDescriptionCreateFromH264ParameterSets(kCFAllocatorDefault,2,parameters,sizes,4,&media.format)!=noErr)return false;
 NSDictionary *attributes=@{(__bridge id)kCVPixelBufferPixelFormatTypeKey:@(kCVPixelFormatType_32BGRA),(__bridge id)kCVPixelBufferIOSurfacePropertiesKey:@{}};
 VTDecompressionOutputCallbackRecord callback{decoded,&media};return VTDecompressionSessionCreate(kCFAllocatorDefault,media.format,NULL,(__bridge CFDictionaryRef)attributes,&callback,&media.decoder)==noErr;
}
}
extern "C" void *ng_media_create(){try{return new Media;}catch(...){return nullptr;}}
extern "C" void ng_media_destroy(void *pointer){delete static_cast<Media *>(pointer);}
extern "C" void ng_media_close(void *pointer){if(pointer)static_cast<Media *>(pointer)->close();}
extern "C" int32_t ng_media_session_active(void *){@autoreleasepool{NSDictionary *session=CFBridgingRelease(CGSessionCopyCurrentDictionary());return session&&[session[(__bridge id)kCGSessionOnConsoleKey] boolValue]&&![session[@"CGSSessionScreenIsLocked"] boolValue]?1:0;}}
extern "C" int32_t ng_media_prepare_host(void *pointer,uint32_t caps,int32_t (*active)(void *),void *context,uint32_t *actual){
 if(!pointer||!active||!active(context))return -1;*actual=caps&ng_apple_host_capabilities(1);return (*actual&1)?0:-1;
}
extern "C" int32_t ng_media_host_open(void *pointer,uint32_t caps,uint32_t *width,uint32_t *height,uint32_t *fps){auto &media=*static_cast<Media *>(pointer);if(!media.host)media.host=ng_apple_host_media_create();return media.host?ng_apple_host_media_open(media.host,caps,media.quality,media.display,width,height,fps):-1;}
extern "C" int32_t ng_media_host_poll(void *pointer,uint32_t *kind,uint8_t *bytes,size_t capacity,size_t *length){auto &media=*static_cast<Media *>(pointer);return media.host?ng_apple_host_media_poll(media.host,kind,bytes,capacity,length):-1;}
extern "C" int32_t ng_media_keyframe(void *pointer){auto &media=*static_cast<Media *>(pointer);return media.host?ng_apple_host_media_request_keyframe(media.host):-1;}
extern "C" int32_t ng_media_displays(ng_media_display *out, size_t capacity) {
 CGDirectDisplayID ids[32];
 uint32_t count=0;
 if (!out || CGGetActiveDisplayList(32,ids,&count)!=kCGErrorSuccess) return -1;
 if (count>capacity) count=uint32_t(capacity);
 for(uint32_t i=0;i<count;++i) {
  auto bounds=CGDisplayBounds(ids[i]);
  out[i]={ids[i], int32_t(bounds.origin.x),int32_t(bounds.origin.y),
          uint32_t(bounds.size.width),uint32_t(bounds.size.height)};
 }
 return int32_t(count);
}
extern "C" int32_t ng_media_configure_host(void *pointer,uint32_t quality,uint64_t display) {
 if(!pointer || quality>4 || display>UINT32_MAX) return -1;
 auto &media=*static_cast<Media *>(pointer);
 media.quality=quality;
 media.display=uint32_t(display);
 return 0;
}
extern "C" int32_t ng_media_input(void *pointer,const char *text,size_t size,int32_t (*active)(void *),void *context){auto &media=*static_cast<Media *>(pointer);return media.host?ng_apple_host_media_input(media.host,text,size,active,context):-1;}
extern "C" int32_t ng_media_clipboard(void *pointer,int32_t get,const char *text,size_t size,char *output,size_t capacity,size_t *length,int32_t (*active)(void *),void *context){auto &media=*static_cast<Media *>(pointer);return ng_apple_host_clipboard(media.host,get,text,size,output,capacity,length,active,context);}
extern "C" int32_t ng_media_viewer_open(void *pointer,uint32_t,uint32_t,uint32_t,uint32_t,ng_media_frame sink,void *context){auto &media=*static_cast<Media *>(pointer);media.sink=sink;media.context=context;return 0;}
extern "C" int32_t ng_media_video(void *pointer,const uint8_t *bytes,size_t length,int64_t timestamp){try{
 auto &media=*static_cast<Media *>(pointer);if(!bytes||!length||length>4194304)return -1;
 std::vector<std::pair<size_t,size_t>> starts;for(size_t i=0;i+3<length;){if(bytes[i]==0&&bytes[i+1]==0&&bytes[i+2]==1){starts.emplace_back(i,i+3);i+=3;}else if(i+4<length&&bytes[i]==0&&bytes[i+1]==0&&bytes[i+2]==0&&bytes[i+3]==1){starts.emplace_back(i,i+4);i+=4;}else ++i;}
 if(starts.empty())return -1;std::vector<uint8_t> packet;
 for(size_t i=0;i<starts.size();++i){const auto start=starts[i].second,end=i+1<starts.size()?starts[i+1].first:length;if(start>=end)continue;const auto type=bytes[start]&31;
  if(type==7||type==8){auto value=std::vector<uint8_t>(bytes+start,bytes+end);auto &parameter=type==7?media.sps:media.pps;if(parameter!=value){if(media.decoder){VTDecompressionSessionWaitForAsynchronousFrames(media.decoder);VTDecompressionSessionInvalidate(media.decoder);CFRelease(media.decoder);media.decoder=nullptr;}if(media.format){CFRelease(media.format);media.format=nullptr;}parameter=std::move(value);}continue;}
  const auto size=uint32_t(end-start);packet.push_back(uint8_t(size>>24));packet.push_back(uint8_t(size>>16));packet.push_back(uint8_t(size>>8));packet.push_back(uint8_t(size));packet.insert(packet.end(),bytes+start,bytes+end);
 }
 if(packet.empty())return 0;if(!format(media))return -1;CMBlockBufferRef block=nullptr;CMSampleBufferRef sample=nullptr;
 if(CMBlockBufferCreateWithMemoryBlock(kCFAllocatorDefault,NULL,packet.size(),kCFAllocatorDefault,NULL,0,packet.size(),0,&block)!=kCMBlockBufferNoErr)return -1;
 if(CMBlockBufferReplaceDataBytes(packet.data(),block,0,packet.size())!=kCMBlockBufferNoErr){CFRelease(block);return -1;}
 CMSampleTimingInfo timing{kCMTimeInvalid,CMTimeMake(timestamp,10000000),kCMTimeInvalid};size_t size=packet.size();auto result=CMSampleBufferCreateReady(kCFAllocatorDefault,block,media.format,1,1,&timing,1,&size,&sample);CFRelease(block);if(result!=noErr)return -1;
 result=VTDecompressionSessionDecodeFrame(media.decoder,sample,kVTDecodeFrame_EnableAsynchronousDecompression,NULL,NULL);CFRelease(sample);return result==noErr?0:-1;
}catch(...){return -1;}}
extern "C" int32_t ng_media_audio(void *pointer,const uint8_t *bytes,size_t length){@autoreleasepool{try{
 auto &media=*static_cast<Media *>(pointer);if(!bytes||length>3840||length%4)return -1;
 AVAudioFormat *format=[[AVAudioFormat alloc]initWithCommonFormat:AVAudioPCMFormatFloat32 sampleRate:48000 channels:2 interleaved:NO];
 if(!media.engine){media.engine=[AVAudioEngine new];media.node=[AVAudioPlayerNode new];[media.engine attachNode:media.node];[media.engine connect:media.node to:media.engine.mainMixerNode format:format];NSError *error=nil;if(![media.engine startAndReturnError:&error]){media.engine=nil;media.node=nil;return -1;}[media.node play];}
 auto state=media.audio;if(state->pending.load()>=8)return 0;AVAudioPCMBuffer *buffer=[[AVAudioPCMBuffer alloc]initWithPCMFormat:format frameCapacity:AVAudioFrameCount(length/4)];buffer.frameLength=buffer.frameCapacity;
 for(size_t i=0;i<length/4;++i)for(size_t channel=0;channel<2;++channel){const auto index=(i*2+channel)*2;const auto sample=int16_t(uint16_t(bytes[index])|(uint16_t(bytes[index+1])<<8));buffer.floatChannelData[channel][i]=float(sample)/32768.0f;}
 ++state->pending;[media.node scheduleBuffer:buffer completionHandler:^{--state->pending;}];return 0;
}catch(...){return -1;}}}
