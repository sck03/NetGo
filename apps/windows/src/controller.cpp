#include "connection.hpp"
#include "connection_policy.hpp"
#include "ui_preferences.hpp"
#include <algorithm>
#include <openssl/rand.h>
#include <shared_mutex>

namespace netgo {
bool recoverableConnectionError(const std::string& error) {
 static constexpr const char* retryable[] = {"lease_expired", "control_timeout", "control_unreachable",
  "control_dns_failed", "no_trusted_control_entry", "engine_connect_timeout", "engine_recovering"};
 return std::find(std::begin(retryable), std::end(retryable), error) != std::end(retryable);
}
void Controller::closeRemote(){
 std::lock_guard lock(mutex_);remoteReady_=false;remoteContext_=Json::object();
 for(auto& job:remoteJobs_)job->result.set_value({{"error","remote_site_disconnected"}});
 remoteJobs_.clear();
 remoteWake_.notify_all();
}
Json Controller::remoteCall(const Json& request,const std::function<bool()>& active){
 if(active&&!active())throw Error("cancelled");
 auto job=std::make_shared<RemoteJob>();job->request=request;auto future=job->result.get_future();
 {std::lock_guard lock(mutex_);if(!remoteReady_||cancel_||request.value("site","")!=remoteContext_.value("site_id",""))throw Error("remote_site_disconnected");
  if(request.contains("host_owner") && (request.at("host_owner") != remoteContext_.at("host_owner") ||
     request.value("generation",uint64_t{}) != generation_))throw Error("remote_site_disconnected");
  if(request.at("action")=="remote-context")return remoteContext_;
  if(remoteJobs_.size()>=8)throw Error("remote_busy");
  remoteJobs_.push_back(job);}
 remoteWake_.notify_one();
 const auto deadline=Clock::now()+std::chrono::seconds(25);
 while(future.wait_for(std::chrono::milliseconds(25))!=std::future_status::ready){
  if(active&&!active()){job->abandoned=true;throw Error("cancelled");}
  if(Clock::now()>=deadline){job->abandoned=true;throw Error("remote_control_timeout");}
 }
 return future.get();
}
Controller::Controller(std::filesystem::path root,bool engineEnabled):root_(std::move(root)),engineEnabled_(engineEnabled) {
 secureDirectory(root_);
 auto file=root_/L".generation";
 if(std::filesystem::exists(file)){
  auto saved=readFile(file,32);
  if(saved.empty()||saved.find_first_not_of("0123456789")!=std::string::npos)throw Error("invalid_generation");
  generation_=std::stoull(saved);
  if(generation_>UINT64_MAX-1000000)throw Error("invalid_generation");
 }
 status_["generation"]=generation_;
}
Controller::~Controller(){try{disconnect();}catch(...){}}
Json Controller::status(){
 std::lock_guard lock(mutex_);
 auto result=status_;auto name=result.value("state","");
 const bool active=remoteReady_&&!cancel_&&remoteActiveState(name);
 result["remote_active"]=active;result["remote_ready"]=active&&name!="recovering";
 if(active && remoteContext_.value("remembered",false))result["host_owner"]=remoteContext_.at("host_owner");
 return result;
}
void Controller::state(uint64_t gen,const std::string& name,const std::string& error,const Json& fields) {
 std::lock_guard lock(mutex_);if(gen!=generation_)return;
 if(status_.value("state","")!=name||status_.value("error","")!=error){
  logs_.push_back({{"time",std::time(nullptr)},{"state",name},{"error",error}});
  if(logs_.size()>200)logs_.erase(logs_.begin());
 }
 if(name=="failed"||name=="disconnected")status_={{"generation",gen}};
 status_["state"]=name;status_["error"]=error;status_.update(fields);
}
Json Controller::profiles() {
 Json result=Json::array();
 for(const auto& f:std::filesystem::directory_iterator(root_))if(f.is_regular_file()&&f.path().extension()==L".json"){
  try{auto p=Json::parse(readFile(f.path()));validateProfile(p);result.push_back(p);}catch(const std::exception&){}
 }return result;
}
void Controller::importProfile(const Json& p,bool replaceTrust) {
 std::lock_guard op(operation_);validateProfile(p);auto s=status();
 if(cleanupFailed_)throw Error("engine_cleanup_failed");
 if(s["state"]!="disconnected"&&s["state"]!="failed")throw Error("disconnect_before_edit");
 std::string id=p.at("ID");auto file=root_/wide(id+".json");
 if(std::filesystem::exists(file)){
  auto old=Json::parse(readFile(file));
  try{validateProfileUpdate(old,p);}catch(const Error&){if(!replaceTrust||old.at("ID")!=p.at("ID")||old.at("Protocol")!=p.at("Protocol")||p.value("ConfigRevision",uint64_t(0))<=old.value("ConfigRevision",uint64_t(0)))throw;}
  if(profileTrustIdentity(old)!=profileTrustIdentity(p)){
   credentialDelete("password/"+id);
   UiPreferences::update([&](auto& settings) { settings.forgetSite(id); }, root_);
  }
 }atomicFile(file,p.dump(2));
}
void Controller::disconnectLocked() {
 cancel_=true;
 closeRemote();
 {std::lock_guard lock(mutex_);++generation_;status_={{"state","disconnecting"},{"generation",generation_}};}
 if(worker_.joinable())worker_.join();
 if(cleanupFailed_){
  std::atomic_bool stop=false;
  try{engineCall({{"action","down"}},stop);cleanupFailed_=false;}
  catch(...){std::lock_guard lock(mutex_);status_={{"state","failed"},{"error","engine_cleanup_failed"},{"generation",generation_}};throw Error("engine_cleanup_failed");}
 }
 {std::lock_guard lock(mutex_);status_={{"state","disconnected"},{"generation",generation_}};}
}
void Controller::disconnect(){std::lock_guard op(operation_);disconnectLocked();}
void Controller::recoverEngine(){
 std::lock_guard op(operation_);
 cleanupFailed_=true;
 disconnectLocked();
}
void Controller::connect(const Json& r) {
 std::lock_guard op(operation_);std::string id=r.at("site");
 if(!validSiteID(id))throw Error("invalid_site");
 auto p=Json::parse(readFile(root_/wide(id+".json")));validateProfile(p);
 if(p.at("ID")!=id)throw Error("invalid_site");
 std::string alias=r.value("alias",""),password=r.value("password","");
 bool remember=r.value("remember",false);
 if(r.value("startup",false)){
  auto settings=UiPreferences::load(root_);
  const auto state=status().value("state","");
  if(!settings.autoConnect || settings.autoConnectSite!=id || (state!="disconnected" && state!="failed"))return;
  if(alias.empty() || !password.empty() || !remember || r.value("replace",false) || r.value("internet",false))throw Error("invalid_request");
 }
 if(password.empty()){
  auto saved=rememberedLogin(p);
  if(saved.contains("password")){
   if(alias.empty()||alias==saved.at("alias").get<std::string>()){alias=saved.at("alias");password=saved.at("password");}
   wipe(saved["password"].get_ref<std::string&>());
  }
 }
 if(alias.empty()||password.empty()||alias.size()>256||password.size()>2048)throw Error("credentials_required");
 disconnectLocked();cancel_=false;uint64_t gen;
 {std::lock_guard lock(mutex_);gen=++generation_;atomicFile(root_/L".generation",std::to_string(gen));status_={{"generation",gen},{"state","probing"},{"site_id",id}};}
 worker_=std::thread([this,gen,p,alias,password=std::move(password),remember,replace=r.value("replace",false),internet=r.value("internet",false)]() mutable{
  unsigned retries = 0;
  while (!cancel_) {
   try { run(gen,p,alias,std::move(password),replace,remember,internet); break; }
   catch (const std::exception& e) {
    wipe(password);
    std::string error=e.what();if(!validErrorCode(error))error="connection_failed";
    if (cancel_) break;
    if (cleanupFailed_) error = "engine_cleanup_failed";
    const auto allowed = [&] {
     auto settings = UiPreferences::load(root_);
     return remember && settings.autoConnect && settings.autoConnectSite == p.at("ID").get<std::string>();
    };
    if (!recoverableConnectionError(error) || !allowed()) { state(gen,"failed",error); break; }
    state(gen,"recovering",error);
    const unsigned seconds = std::min(30u, 1u << std::min(retries++, 5u));
    for (unsigned i=0; i<seconds*5 && !cancel_; ++i) Sleep(200);
    if (cancel_) break;
    if (!allowed()) { state(gen,"failed",error); break; }
    try {
     auto latest = Json::parse(readFile(root_/wide(p.at("ID").get<std::string>()+".json")));
     validateProfileUpdate(p, latest);
     p = std::move(latest);
     auto saved = rememberedLogin(p);
     if (!saved.contains("password") || !sameRecoveryAccount(alias, saved.value("alias", ""))) {
      if (saved.contains("password")) wipe(saved["password"].get_ref<std::string&>());
      state(gen,"failed","credentials_required"); break;
     }
     password = std::move(saved["password"].get_ref<std::string&>());
     // Recovery is a new authorization, never permission to replace another device.
     replace = false;
     std::lock_guard lock(mutex_);
     if (cancel_ || gen != generation_) break;
     gen = ++generation_;
     atomicFile(root_/L".generation",std::to_string(gen));
     status_={{"generation",gen},{"state","probing"},{"site_id",p.at("ID")}};
    } catch (...) { state(gen,"failed","credentials_required"); break; }
   }
  }
  wipe(password);
 });
 wipe(password);
}
void Controller::run(uint64_t gen,Json p,std::string alias,std::string password,bool replace,bool remember,bool internet) {
 std::string seed,token,refresh,jwt;Json lease=Json::object();std::unique_ptr<Transport> transport;
 std::shared_timed_mutex authMutex;std::atomic_bool remoteStop=false;
 bool prepared=false, refreshPending=false;
 const auto scope=accountScope(p.at("ID"),alias);
 auto check=[&]{if(cancel_)throw Error("cancelled");};
 auto engine=[&](const std::string& action,const Json& fields=Json::object()){
  if(!engineEnabled_)throw Error("engine_disabled_in_test");
  check();auto profile=p;profile["ID"]=scope;Json request={{"action",action},{"profile",profile},{"internet",internet}};request.update(fields);
  if (action == "routes") request["resources"] = engineRouteResources(fields.at("resources"));
  return engineCall(request,cancel_);
 };
 auto cleanup=[&]{
  remoteStop=true;
  closeRemote();
  std::atomic_bool cleanupCancel=false;
  if(transport&&!token.empty()&&lease.contains("id"))try{transport->call("DELETE","/netgo/v2/sessions/"+lease["id"].get<std::string>(),nullptr,seed,token,"",{{},true});}catch(...){}
  if(prepared)try{engineCall({{"action","down"}},cleanupCancel);cleanupFailed_=false;}catch(...){cleanupFailed_=true;}
  wipe(password);wipe(seed);wipe(token);wipe(refresh);wipe(jwt);
 };
 try {
  transport=std::make_unique<Transport>(p,std::chrono::seconds(30),[&]{return cancel_.load()||remoteStop.load();});transport->select();check();
  state(gen,"authenticating","",{{"control",transport->kind()},{"control_candidate",transport->candidate()}});
  std::string id=p.at("ID");seed=credentialRead("device/"+scope);
  if(seed.empty()){seed.resize(32);if(RAND_bytes(reinterpret_cast<unsigned char*>(seed.data()),32)!=1)throw Error("random_failed");credentialWrite("device/"+scope,seed);}
  // Prepare disconnects old engine state before producing this profile's WireGuard key.
  prepared=true;auto wg=engine("prepare").at("wireguard_key");
  auto verifier=randomID();
  auto tx=transport->call("POST","/netgo/v2/auth/transactions",{{"site_id",id},{"public_key",publicKey(seed)},{"wireguard_key",wg},{"challenge",sha256(verifier,true)}});
  check();std::string proof="netgo-native-v1\n"+id+"\n"+tx.at("id").get<std::string>()+"\n"+tx.at("nonce").get<std::string>();
  std::string base="/netgo/v2/auth/transactions/"+tx.at("id").get<std::string>();
  transport->call("POST",base+"/complete",{{"Alias",alias},{"Password",password},{"Signature",signature(seed,proof)}});check();
  auto auth=transport->call("POST",base+"/exchange",{{"Verifier",verifier},{"Signature",signature(seed,proof+"\nexchange\n"+verifier)}});
  wipe(verifier);token=auth.at("token");refresh=auth.value("refresh_token","");
  auto deviceID=auth.at("device_id").get<std::string>();
  auto userID=auth.at("user").at("id").get<std::string>();
  auto authExpires=parseTime(auth.at("expires_at"));jwt=auth.at("id_token");auth=Json::object();
  auto next=transport->call("GET","/netgo/v2/site",nullptr,seed,token);validateProfileUpdate(p,next);next["Name"]=p["Name"];check();
  if(next!=p){
   auto updated=std::make_unique<Transport>(next,std::chrono::seconds(30),[&]{return cancel_.load()||remoteStop.load();});updated->select();check();
   atomicFile(root_/wide(id+".json"),next.dump(2));p=std::move(next);transport=std::move(updated);
   state(gen,"authenticating","",{{"control",transport->kind()},{"control_candidate",transport->candidate()}});
  }
  auto connected = [](const Json& status) {
   const auto name = status.value("state","");
   return name=="Connected" || name=="connected";
  };
  auto connectEngine = [&] {
   engine("login",{{"id_token",jwt}});
   engine("up");
   const bool initial = !lease.contains("expires_at");
   if(initial)state(gen,"negotiating");
   const auto timeout=Clock::now()+std::chrono::seconds(45);
   while(Clock::now()<timeout){
    check();
    if(!initial && transport->now()>=parseTime(lease.at("expires_at")))throw Error("lease_expired");
    if(connected(engine("status")))return;
    Sleep(200);
   }
   throw Error("engine_connect_timeout");
  };
  connectEngine();
  check();auto peer=transport->call("GET","/netgo/v2/peer",nullptr,seed,token);
  lease = transport->acquireLease({{"peer_id",peer.at("ID")},{"generation",gen},{"replace",replace}}, seed, token);
  if(internet&&p.value("InternetDNS",Json::array()).empty())throw Error("internet_not_configured");
  auto installRoutes = [&](Json& next) {
   auto resources = selectedResources(next.at("resources"), internet);
   routeConflicts(resources);
   engine("routes", {{"resources",resources}});
   next["resources"] = std::move(resources);
  };
  installRoutes(lease);
  check();
  const auto owner=sha256(Json::array({profileTrustIdentity(p),userID,deviceID}).dump());
  UiPreferences::update([&](auto& settings){settings.verifiedLogin(id,owner,remember);},root_);
  if(remember)rememberLogin(p,alias,password);else credentialDelete("password/"+id);
  wipe(password);state(gen,lease.at("resources").empty()?"connected":"negotiating","",{{"lease",lease},{"internet",internet}});
  {std::lock_guard lock(mutex_);remoteContext_={{"site_id",id},{"credential_scope",scope},{"host_owner",owner},{"remembered",remember},{"user_id",userID},{"device_id",deviceID},{"generation",gen},{"lease",{{"ip",lease.at("ip")}}},{"public_key",publicKey(seed)}};remoteReady_=true;}
  auto remoteWork=[&](const std::shared_ptr<RemoteJob>& job){
   if(!job||job->abandoned)return;
   try{
    check();auto method=job->request.value("method",""),path=job->request.value("path","");
    if(!remoteAllowed(method,path))throw Error("remote_invalid_operation");
    std::shared_lock authLock(authMutex, std::defer_lock);
    while (!authLock.try_lock_for(std::chrono::milliseconds(25))) {
     check();
     if (remoteStop || job->abandoned) throw Error("cancelled");
    }
    check();
    if (remoteStop || job->abandoned) throw Error("cancelled");
    if (refreshPending) throw Error("authentication_refresh_pending");
    auto value=transport->call(method,path,job->request.value("body",Json()),seed,token,job->request.value("idempotency",""),{[&]{return job->abandoned.load();}});
    check();job->result.set_value(std::move(value));
   }catch(const std::exception& e){job->result.set_value({{"error",e.what()}});}
  };
  // Join before remoteWork leaves scope, including during exception unwinding.
  std::jthread remoteWorker([&](std::stop_token stop) {
   std::stop_callback wake(stop, [&] {
    std::lock_guard lock(mutex_);
    remoteStop = true;
    remoteWake_.notify_all();
   });
   while(!remoteStop&&!cancel_){
    std::shared_ptr<RemoteJob> job;
    {std::unique_lock lock(mutex_);remoteWake_.wait(lock,[&]{return remoteStop||cancel_||!remoteJobs_.empty();});
     if(remoteStop||cancel_)break;
     job=remoteJobs_.front();remoteJobs_.pop_front();}
    remoteWork(job);
   }
  });
  auto renewed=Clock::now();int failed=0;
  std::chrono::system_clock::time_point refreshAt{};
  bool refreshFailed=false;
  EngineRestore restore;
  auto restoreEngine = [&] {
   state(gen,"recovering","engine_recovering");
   connectEngine();
   engine("routes",{{"resources",lease.at("resources")}});
  };
  while(!cancel_) {
   for(int i=0;i<25&&!cancel_;++i)Sleep(200);
   check();
   if(transport->now()>=parseTime(lease.at("expires_at")))throw Error("lease_expired");
   if(transport->now()>=authExpires)throw Error("unauthorized");
   if(refreshFailed&&transport->now()<refreshAt)continue;
   try{
    transport->recover();check();
    if(authExpires-transport->now()<std::chrono::minutes(2)&&!refresh.empty()&&transport->now()>=refreshAt){
     refreshFailed=true;
     std::unique_lock authLock(authMutex, std::defer_lock);
     const auto refreshDeadline = Clock::now() + std::chrono::seconds(4);
     while (!authLock.try_lock_for(std::chrono::milliseconds(25))) {
      check();
      if (Clock::now() >= refreshDeadline) throw Error("control_timeout");
     }
     check();
     refreshPending = true;
     Json authNew;
     for (int attempt = 0; attempt < 2; ++attempt) {
      check();
      try {
       RequestOptions options;
       options.deadline = std::min(refreshDeadline, Clock::now() + std::chrono::seconds(2));
       authNew = transport->call("POST", "/netgo/v2/auth/refresh", {{"refresh_token", refresh}}, seed, token, "", options);
       if (authNew.value("token", "").empty()) throw Error("invalid_auth_response");
       break;
      } catch (const Error& e) {
       const std::string error = e.what();
       if (attempt || cancel_ || error == "unauthorized" || error == "forbidden" || error == "not_found" || error == "rate_limited" || Clock::now() >= refreshDeadline) throw;
      }
     }
     auto nextToken = authNew.at("token").get<std::string>();
     auto nextRefresh = authNew.value("refresh_token", "");
     auto nextJWT = authNew.at("id_token").get<std::string>();
     auto nextExpiry = parseTime(authNew.at("expires_at"));
     refreshAt=nextAuthRefresh(transport->now(),authExpires,nextExpiry);
     const bool tokenChanged=jwt!=nextJWT;
     wipe(token); wipe(refresh); wipe(jwt);
     token = std::move(nextToken); refresh = std::move(nextRefresh); jwt = std::move(nextJWT); authExpires = nextExpiry;
     refreshPending = false;
     refreshFailed = false;
     authLock.unlock();
     if(tokenChanged)restore.require();
    }
    restore.retry(restoreEngine);
    // Recover an offline peer before renewal; the authority correctly refuses
    // leases for disconnected peers. A new tick must observe it connected.
    auto data=engine("status");
    if(!connected(data)){
     restore.require();
     restore.retry(restoreEngine);
     throw Error("engine_recovering");
    }
    if(transport->now()>=parseTime(lease.at("expires_at")))throw Error("lease_expired");
    if(Clock::now()-renewed>=std::chrono::seconds(30)||parseTime(lease.at("expires_at"))-transport->now()<std::chrono::seconds(40)){
     auto next=transport->call("POST","/netgo/v2/sessions/"+lease.at("id").get<std::string>()+"/renew",{{"Generation",gen}},seed,token);
     installRoutes(next);
     lease=std::move(next);
     renewed=Clock::now();
     {std::lock_guard lock(mutex_);remoteContext_["lease"]["ip"]=lease.at("ip");}
    }
    failed=0;
    auto path=data.value("path","negotiating");state(gen,!lease.at("resources").empty()&&path=="negotiating"?"negotiating":"connected","",{{"data",data},{"lease",lease},{"control",transport->kind()},{"control_candidate",transport->candidate()}});
   }catch(const Error& e){
    std::string error=e.what();
    if(error=="unauthorized"||error=="forbidden"||error=="not_found"||error=="lease_expired"||error=="session_conflict")throw;
    state(gen,"recovering",error);++failed;
    if(refreshFailed)refreshAt=transport->now()+std::max(std::chrono::seconds(5),e.retryAfter);
    // Bounded backoff remains below the server lease deadline.
    for(int i=0;i<std::min(failed,4)*5&&!cancel_;++i)Sleep(200);
   }
  }
 }catch(...){cleanup();throw;}
 cleanup();
}
Json Controller::dispatch(const Json& r,const std::function<bool()>& active) {
 try {
  if(!r.is_object()||!r.contains("action")||!r["action"].is_string())throw Error("invalid_request");
  std::string action=r["action"];
  if(action=="status")return status();
  if(action=="remote-context"||action=="remote-call")return remoteCall(r,active);
  if(action=="profiles")return profiles();
  if(action=="import"){importProfile(r.at("profile"),r.value("replace_trust",false));return {{"imported",true}};}
  if(action=="connect"){connect(r);return status();}
  if(action=="disconnect"){disconnect();return status();}
  if(action=="logs"){std::lock_guard lock(mutex_);return logs_;}
  if(action=="diagnostic"){std::lock_guard lock(mutex_);return safeDiagnostic(status_,logs_);}
  if(action=="clear-logs"){std::lock_guard lock(mutex_);logs_=Json::array();return {{"cleared",true}};}
  if(action=="credential-info"||action=="forget"||action=="delete"){
   std::string id=r.at("site");if(!validSiteID(id))throw Error("invalid_site");
   if(action=="credential-info"){
    std::lock_guard op(operation_);auto p=Json::parse(readFile(root_/wide(id+".json")));
    if(p.at("ID")!=id)throw Error("invalid_site");
    auto saved=rememberedLogin(p);
    auto result=Json({{"alias",saved.value("alias","")},{"remembered",saved.contains("password")}});
    if(saved.contains("password"))wipe(saved["password"].get_ref<std::string&>());
    return result;
   }
   std::lock_guard op(operation_);auto s=status();if(s["state"]!="disconnected"&&s["state"]!="failed")throw Error("disconnect_before_edit");
   if(cleanupFailed_)throw Error("engine_cleanup_failed");
   if(action=="delete"&&engineEnabled_){
    auto file=root_/wide(id+".json");
    if(std::filesystem::exists(file)){
     auto p=Json::parse(readFile(file));std::atomic_bool stop=false;
     for(const auto& target:credentialTargets("device/"+accountPrefix(id))){
      auto profile=p;profile["ID"]=target.substr(7);
      try{engineCall({{"action","remove"},{"profile",profile}},stop);}catch(const Error& e){if(std::string(e.what())!="engine_missing")throw;}
     }
    }
   }
   credentialDelete("password/"+id);
   UiPreferences::update([&](auto& settings) { settings.forgetSite(id); }, root_);
   if(action=="delete"){for(const auto& target:credentialTargets("device/"+accountPrefix(id)))credentialDelete(target);std::filesystem::remove(root_/wide(id+".json"));}
   return {{"done",true}};
  }
  throw Error("unsupported_action");
 }catch(const Error& e){return {{"error",e.what()}};}
 catch(const std::exception&){return {{"error","invalid_request"}};}
}
}
