#include "common.hpp"
#include <wincrypt.h>
#include <algorithm>
#include <cctype>
#include "protocol_text.hpp"
#include <charconv>
#include <sstream>

namespace netgo {
Address address(const std::string& s) {
 const auto colon = s.rfind(':');
 if (colon == std::string::npos || !colon || s.size() - colon > 6) throw Error("invalid_candidate");
 unsigned short port{};
 const auto end = s.data() + s.size();
 auto parsed = std::from_chars(s.data() + colon + 1, end, port);
 if (parsed.ec != std::errc{} || parsed.ptr != end || !port) throw Error("invalid_candidate");
 auto host = s.substr(0, colon);
 if(host.front()=='['){
  if(host.back()!=']' || host.find('\0')!=std::string::npos)throw Error("invalid_candidate");
  host=host.substr(1,host.size()-2);in6_addr ip{};
  if(InetPtonA(AF_INET6,host.c_str(),&ip)!=1)throw Error("invalid_candidate");
 } else if(!tokenChars(host,"_.-"))throw Error("invalid_candidate");
 return {host,port};
}
std::string originHost(const std::string& s) {
 constexpr std::string_view prefix = "https://";
 if (!s.starts_with(prefix) || s.find('_') != std::string::npos) throw Error("invalid_https_origin");
 auto authority = s.substr(prefix.size());
 if (authority.ends_with(']') || authority.find(':') == std::string::npos) authority += ":443";
 std::string host;
 try { host = address(authority).host; } catch (const Error&) { throw Error("invalid_https_origin"); }
 std::transform(host.begin(),host.end(),host.begin(),[](unsigned char c){return char(std::tolower(c));});return host;
}
void validateProfile(const Json& p) {
 static const std::vector<std::string> allowed={"Protocol","ConfigRevision","ID","Name","Origin","Candidates","CA","GatewayPeerID","GatewayIP","LocalRelay","AuxiliaryRelay","InternetDNS"};
 if(!p.is_object())throw Error("invalid_profile");
 for(auto i=p.begin();i!=p.end();++i)if(std::find(allowed.begin(),allowed.end(),i.key())==allowed.end())throw Error("unknown_profile_field");
 std::string id=p.at("ID");
 if(p.contains("ConfigRevision")&&(!p["ConfigRevision"].is_number_unsigned()&&!p["ConfigRevision"].is_number_integer()))throw Error("invalid_profile_revision");
 if(p.contains("ConfigRevision")&&(p["ConfigRevision"]<0||p["ConfigRevision"]>9007199254740991ULL))throw Error("invalid_profile_revision");
 if(!validSiteID(id)||p.at("Protocol")!=2)throw Error("unsupported_profile");
 auto name=p.at("Name").get<std::string>();if(name.empty()||name.size()>256)throw Error("invalid_profile_name");
 wide(name);originHost(p.at("Origin"));
 const auto& candidates=p.at("Candidates");if(!candidates.is_array()||candidates.empty()||candidates.size()>8)throw Error("invalid_candidates");
 bool direct=false;std::vector<std::string> ids;
 for(const auto& c:candidates) {
  if(!c.is_object()||c.size()!=3||!c.contains("ID")||!c.contains("Address")||!c.contains("Kind"))throw Error("invalid_candidate");
  std::string ci=c.at("ID");if(!validSiteID(ci)||std::find(ids.begin(),ids.end(),ci)!=ids.end())throw Error("duplicate_candidate");
  ids.push_back(ci);address(c.at("Address"));std::string kind=c.at("Kind");
  if(kind!="direct"&&kind!="auxiliary")throw Error("invalid_candidate_kind");
  direct|=kind=="direct";
 }
 if(!direct)throw Error("direct_candidate_required");
 in_addr ip{};if(InetPtonA(AF_INET,p.at("GatewayIP").get<std::string>().c_str(),&ip)!=1)throw Error("invalid_gateway_ip");
 auto dns=p.value("InternetDNS",Json::array());if(!dns.is_array()||dns.size()>3)throw Error("invalid_profile");
 for(const auto& value:dns){in_addr address{};if(!value.is_string()||InetPtonA(AF_INET,value.get<std::string>().c_str(),&address)!=1)throw Error("invalid_profile");auto number=ntohl(address.s_addr);if((number>>24)==0||(number>>24)==127||number>=0xe0000000||(number&0xffff0000)==0xa9fe0000)throw Error("invalid_profile");}
 auto ca=p.value("CA","");if(ca.size()>32*1024)throw Error("invalid_ca");
 if(!ca.empty()){
  DWORD size=0;
  if(!CryptStringToBinaryA(ca.data(),DWORD(ca.size()),CRYPT_STRING_BASE64HEADER,nullptr,&size,nullptr,nullptr))throw Error("invalid_ca");
  std::vector<BYTE> encoded(size);
  if(!CryptStringToBinaryA(ca.data(),DWORD(ca.size()),CRYPT_STRING_BASE64HEADER,encoded.data(),&size,nullptr,nullptr))throw Error("invalid_ca");
  auto cert=CertCreateCertificateContext(X509_ASN_ENCODING,encoded.data(),size);
  if(!cert)throw Error("invalid_ca");
  CertFreeCertificateContext(cert);
 }
}
Json profileEndpoints(const Json& profile,const std::string& direct,const std::string& auxiliary) {
 Json next=profile;next["Candidates"]=Json::array();
 for(const auto& group:std::vector<std::pair<std::string,std::string>>{{"direct",direct},{"auxiliary",auxiliary}}){
  std::istringstream stream(group.second);std::string endpoint;
  while(stream>>endpoint){
   address(endpoint);
   for(const auto& item:next["Candidates"])if(item.at("Address")==endpoint)throw Error("duplicate_candidate");
   Json candidate;
   for(const auto& old:profile.at("Candidates"))if(old.at("Kind")==group.first&&old.at("Address")==endpoint){candidate=old;break;}
   if(candidate.is_null()){
    unsigned suffix=1;std::string id;
    for(;;){id=group.first+"-"+std::to_string(suffix++);bool used=false;for(const auto& old:profile.at("Candidates"))used|=old.at("ID")==id;for(const auto& old:next["Candidates"])used|=old.at("ID")==id;if(!used)break;}
    candidate={{"ID",id},{"Kind",group.first},{"Address",endpoint}};
   }
   next["Candidates"].push_back(std::move(candidate));
  }
 }
 // An unchanged form must preserve imported cross-kind ordering and revision.
 auto grouped=profile.at("Candidates");
 std::stable_sort(grouped.begin(),grouped.end(),[](const Json& a,const Json& b){return a.at("Kind")=="direct"&&b.at("Kind")!="direct";});
 if(next["Candidates"]==grouped)next["Candidates"]=profile.at("Candidates");
 validateProfile(next);return next;
}
void validateProfileUpdate(const Json& old,const Json& next) {
 validateProfile(next);
 for(const auto& key:{"ID","Protocol"})if(old.at(key)!=next.at(key))throw Error("site_trust_changed_use_new_id");
 if(originHost(old.at("Origin"))!=originHost(next.at("Origin")))throw Error("site_trust_changed_use_new_id");
 if(old.value("CA","")!=next.value("CA",""))throw Error("site_trust_changed_use_new_id");
 auto previous=old.value("ConfigRevision",uint64_t(0)),revision=next.value("ConfigRevision",uint64_t(0));
 if(revision<previous)throw Error("profile_revision_stale");
 if(previous&&revision==previous){
  for(const auto& key:{"Origin","Candidates","GatewayPeerID","GatewayIP","LocalRelay","AuxiliaryRelay","InternetDNS"})if(old.value(key,Json(""))!=next.value(key,Json("")))throw Error("profile_revision_conflict");
 }
}
std::chrono::system_clock::time_point parseTime(const std::string& s) {
 // Require an explicit RFC3339 timezone; servers may use UTC or local offsets.
 if (s.size() < 20 || s[4]!='-' || s[7]!='-' || s[10]!='T' || s[13]!=':' || s[16]!=':') throw Error("invalid_server_time");
 auto digits = [&](size_t pos, size_t count = 2) {
  unsigned n{};
  const auto end = s.data() + pos + count;
  const auto parsed = std::from_chars(s.data() + pos, end, n);
  if (parsed.ec != std::errc{} || parsed.ptr != end) throw Error("invalid_server_time");
  return int(n);
 };
 std::tm t{};
 t.tm_year=digits(0,4)-1900; t.tm_mon=digits(5)-1; t.tm_mday=digits(8);
 t.tm_hour=digits(11); t.tm_min=digits(14); t.tm_sec=digits(17);
 size_t zone = 19;
 if (s[zone] == '.') {
  zone = s.find_first_not_of("0123456789",20);
  if (zone == 20 || zone == std::string::npos) throw Error("invalid_server_time");
 }
 auto original=t;auto epoch=_mkgmtime64(&t);
 if(epoch<0||t.tm_year!=original.tm_year||t.tm_mon!=original.tm_mon||t.tm_mday!=original.tm_mday||t.tm_hour!=original.tm_hour||t.tm_min!=original.tm_min||t.tm_sec!=original.tm_sec)throw Error("invalid_server_time");
 if (std::string_view(s).substr(zone) != "Z") {
  if (s.size()-zone!=6 || (s[zone]!='+' && s[zone]!='-') || s[zone+3]!=':') throw Error("invalid_server_time");
  int hours=digits(zone+1), minutes=digits(zone+4);
  if (hours>23 || minutes>59) throw Error("invalid_server_time");
  epoch -= (s[zone]=='+'?1:-1)*(hours*3600+minutes*60);
 }
 return std::chrono::system_clock::from_time_t(epoch);
}
}
