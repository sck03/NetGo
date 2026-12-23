#include "remote_input.hpp"
#include "netgo_remote_scroll.hpp"
#include "netgo_remote_client.h"
#include <iostream>
#include <stdexcept>

using namespace netgo::remote;
void check(bool value,const char* message){if(!value)throw std::runtime_error(message);}
int main(){try{
 WheelAccumulator wheel;
 check(x11_wheel_button(1,true)==7&&x11_wheel_button(-1,true)==6,"horizontal X11 direction");
 check(x11_wheel_button(1,false)==4&&x11_wheel_button(-1,false)==5,"vertical X11 direction");
 check(portal_wheel_delta(120,true)==1&&portal_wheel_delta(120,false)==-1,"portal direction");
 for(int i=0;i<19;++i)check(wheel.consume(6,false)==0,"premature fine scroll");
 check(wheel.consume(6,false)==1,"fine scroll lost");
 check(wheel.consume(60,true)==0&&wheel.consume(60,false)==0,"axes mixed");
 check(wheel.consume(-60,false)==0&&wheel.consume(60,true)==1,"direction remainder lost");
 wheel.consume(90,false);wheel.reset();check(wheel.consume(30,false)==0,"release retained wheel remainder");
 check(wheel.consume(-270,false)==-2,"negative multi-step scroll");
 InputQueue q;
 const InputEvent text{{"type","text"},{"text","private"},{"id",42u}};
 for (auto mode : {0,1,2}) {
  check(q.push(text,100),"accepted text");
  if(mode==1) q.push({{"type","release"}},101);
  if(mode==2) q.interrupt();
  const auto result=q.take(1100);
  check(result==InputEvent::array({interrupted_text(text)}) && !valid_input_batch(result),"local terminal receipt only");
  const auto next=q.take(1100);
  check(next.empty() || (next.size()==1 && next[0]["type"]=="release"),"no text replay");
  check(q.take(1100).empty(),"single terminal receipt");
 }
 for(unsigned x=0;x<10000;++x)check(q.push({{"type","move"},{"x",x},{"y",0}},100),"move");
 auto events=q.take(101);check(events.size()==1&&events[0]["x"]==9999,"move coalescing");
 q.push({{"type","key"},{"code",17},{"down",true}},100);
 q.push({{"type","button"},{"button",1},{"down",true}},101);
 q.push({{"type","release"}},102);events=q.take(103);
 check(events.size()==1&&events[0]["type"]=="release","focus release replayed queued input");
 for(unsigned i=0;i<128;++i)check(q.push({{"type","key"},{"code",65},{"down",true}},100),"bounded key");
 check(!q.push({{"type","key"},{"code",65},{"down",true}},100),"overflow reported accepted");
 events=q.take(101);check(events.size()==1&&events[0]["type"]=="release","event overflow failed open");
 unsigned accepted=0;
 for(unsigned i=0;i<10;++i)if(q.push({{"type","text"},{"text",std::string(8192,'\n')}},100))++accepted;
 events=q.take(101);check(valid_input_batch(events)&&events.size()==accepted&&accepted<10,"text backpressure lost accepted text");
 check(ng_remote_input_text_limit()==8192,"native text limit contract");
 std::string unicode;for(unsigned i=0;i<3000;++i)unicode+="界";
 check(!q.push({{"type","text"},{"text",unicode}},100),"UTF-8 byte limit");
 auto pair=InputEvent::array({{{"type","key"},{"code",8},{"down",true}},{{"type","key"},{"code",8},{"down",false}}});
 for(unsigned i=0;i<127;++i)check(q.push({{"type","key"},{"code",65},{"down",true}},100),"key capacity");
 check(!q.push_batch(pair,100)&&q.take(101).size()==127,"partial key pair or erased backlog");
 check(q.push_batch(pair,100)&&q.take(101)==pair,"atomic key pair");
 q.push({{"type","key"},{"code",65},{"down",true}},100);events=q.take(1100);
 check(events.size()==1&&events[0]["type"]=="release","stale input replayed");
 q.push({{"type","key"},{"code",65},{"down",true}},2000);events=q.take(1999);
 check(events.size()==1&&events[0]["type"]=="release","clock rollback replayed input");
 for(const auto& event:InputEvent::array({{{"type","move"},{"x",-1},{"y",0}},{{"type","key"},{"code",256},{"down",true}},{{"type","text"},{"text",std::string(8193,'a')}},{{"type","release"},{"extra",true}},{{"type","button"},{"button",1},{"down",1}}}))check(!q.push(event),"invalid input accepted");
 check(!valid_input_batch(InputEvent::array({{{"type","release"}},{{"type","key"},{"code",0},{"down",true}}})),"mixed invalid batch accepted");
 auto input=ng_remote_input_create();check(input!=nullptr,"queue allocation");
 const std::string key=R"({"type":"key","code":65,"down":true})";
 check(ng_remote_input_push(input,key.data(),key.size())==0,"C push");
 char output[65536];size_t size=99;check(ng_remote_input_read(input,output,1,&size)==NG_REMOTE_CLIENT_INVALID&&size==0,"small output");
 check(ng_remote_input_read(input,output,sizeof(output),&size)==0&&InputEvent::parse(output,output+size).size()==1,"small read consumed input");
 size=99; output[0]='x';
 check(ng_remote_input_read(input,output,sizeof(output),&size)==0 && !size && output[0]=='x',"idle reads must be empty");
 check(!q.push_batch(InputEvent::object({{"type","release"}})),"non-array admitted as a batch");
 auto huge=InputEvent::array();
 for(unsigned i=0;i<8;++i)huge.push_back({{"type","text"},{"text",std::string(input_text_limit,'x')}});
 check(!q.push_batch(huge) && q.take().empty(),"oversized text batch partially enqueued");
 ng_remote_input_destroy(input);
 std::cout<<"PASS bounded input, text, focus, expiry, validation and C ABI\n";return 0;
 }catch(const std::exception& e){std::cerr<<e.what()<<'\n';return 1;}}
