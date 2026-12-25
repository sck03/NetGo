#include "connection.hpp"
#include "host_supervisor.hpp"
#include "remote_runtime.hpp"
#include "desktop_session.hpp"
#include "ui_preferences.hpp"
#include <shellapi.h>

int agentMain(const std::filesystem::path& root,bool test) {
 try {
  WSADATA data{};if(WSAStartup(MAKEWORD(2,2),&data)!=0)return 1;
  if(test)netgo::testPipe(root);
  auto lockName="Local\\NetGoNativeAgent-"+netgo::sid()+(test?"-"+netgo::sha256(netgo::utf8(root.wstring())).substr(0,16):"");
  netgo::Handle mutex(CreateMutexW(nullptr,FALSE,netgo::wide(lockName).c_str()));
  if(!mutex.value)return 1;
  auto ownership=WaitForSingleObject(mutex,0);
  if(ownership!=WAIT_OBJECT_0&&ownership!=WAIT_ABANDONED)return 0;
  netgo::Controller controller(root,!test);std::atomic_bool stop=false;
  // A product restart never resumes a stale privileged engine session.
  // A failed startup cleanup remains visible and blocks connect/shutdown until retried.
  if(!test){
   auto ready=WaitNamedPipeW(L"\\\\.\\pipe\\netgo-netbird",100);
   if(ready||GetLastError()!=ERROR_FILE_NOT_FOUND)try{controller.recoverEngine();}catch(...){}
  }
  netgo::video::MediaRuntime media;
  std::unique_ptr<netgo::HostSupervisor> host;
  if(!test){
   const auto prefs=netgo::UiPreferences::load(root);
   if(!prefs.unattendedSite.empty())
    try{controller.connect({{"site",prefs.unattendedSite},{"remember",true}});}catch(...){}
   using Supervisor = netgo::HostSupervisor;
   host=std::make_unique<Supervisor>([&]() -> Supervisor::Policy {
    const auto prefs=netgo::UiPreferences::load(root);
    if(prefs.unattendedSite.empty() || prefs.unattendedOwner.empty())return {};
    const auto state=controller.status();
    if(!state.value("remote_active",false) || state.value("site_id","")!=prefs.unattendedSite ||
       state.value("host_owner","")!=prefs.unattendedOwner || !netgo::desktop::desktopAvailable())return {};
    return {{prefs.unattendedSite,prefs.unattendedOwner,state.at("generation").get<uint64_t>()},
            state.value("remote_ready",false)};
   },[&](const Supervisor::Target& target,auto active,auto report){
    const auto prefs=netgo::UiPreferences::load(root);
    if(prefs.unattendedSite!=target.site || prefs.unattendedOwner!=target.owner || !netgo::desktop::desktopAvailable())return;
    netgo::desktop::HostCallbacks callbacks{};
    callbacks.running=std::move(active);callbacks.status=std::move(report);
    callbacks.consent=[](const std::string&,uint32_t,int64_t*) -> uint32_t {return 0;};
    callbacks.unattended=true;
    // Cleanup must not depend on free workers in our own bounded IPC pool.
    callbacks.control=[&controller,target](netgo::Json request,const auto& active){
     request["host_owner"]=target.owner;
     request["generation"]=target.generation;
     return controller.dispatch(request,active);
    };
    netgo::desktop::host(media,target.site,std::move(callbacks));
   });
  }
  netgo::servePipe(stop,[&](const netgo::Json& r){
   if(r.value("action","")=="remote-host-stop"){
    const auto site=r.at("site").get<std::string>();
    if(site.empty())return netgo::Json{{"error","invalid_site"}};
    netgo::UiPreferences::update([&](auto& prefs){
     if(prefs.unattendedSite==site)prefs.unattendedSite.clear();
    },root);
    if(host)host->stopSession(site);
    return netgo::Json{{"stopped",true}};
   }
   if(r.value("action","")=="shutdown"){
    if(host)host->shutdown();
    try{controller.disconnect();}catch(const netgo::Error& e){return netgo::Json{{"error",e.what()}};}
    stop=true;return netgo::Json{{"stopped",true}};
   }
   auto result=controller.dispatch(r);
   if(host&&r.value("action","")=="status"){
    const auto state=host->snapshot();
    result["remote_host"]={{"site",state.site},{"running",state.running},{"message",state.message}};
   }
   return result;
  });
  host.reset();
  WSACleanup();return 0;
 }catch(...){return 1;}
}
