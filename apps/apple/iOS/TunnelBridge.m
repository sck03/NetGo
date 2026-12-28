#import "TunnelBridge.h"
#import "netgo_sdk.h"
#import <Security/Security.h>
#import <pthread.h>
#import <unistd.h>

@interface RemoteActivityProbe : NSObject
@property(nonatomic,copy) BOOL (^active)(void);
@end
@implementation RemoteActivityProbe
@end
static int32_t activity(void *pointer) { RemoteActivityProbe *probe=(__bridge RemoteActivityProbe *)pointer;return probe.active&&probe.active()?1:0; }
@interface RustClientOwner : NSObject { @public ng_client *handle; pthread_rwlock_t lock; }
// The SDK borrows this context until destroy succeeds, even after a timeout.
@property(nonatomic,strong) TunnelBridge *callbackContext;
- (BOOL)close;
@end
@implementation RustClientOwner
- (instancetype)init {if((self=[super init]))pthread_rwlock_init(&lock,NULL);return self;}
- (BOOL)close {
    pthread_rwlock_wrlock(&lock);
    BOOL closed = !handle || ng_client_destroy(handle) == 0;
    if (closed) {
        handle = NULL;
        self.callbackContext = nil;
    }
    pthread_rwlock_unlock(&lock);
    return closed;
}
- (void)dealloc {
    NSCAssert(!handle, @"SDK still owns the callback context");
    pthread_rwlock_destroy(&lock);
}
@end
@interface TunnelBridge ()
@property(atomic,strong) RustClientOwner *owner;
@property(nonatomic) int fd;
@property(atomic) BOOL cancelled;
- (NSData *)readKey:(NSString *)scope error:(NSError **)error;
- (BOOL)writeKey:(NSString *)scope key:(NSData *)key error:(NSError **)error;
- (int)configure:(NSString *)settings;
@end
static int32_t read_key(void *pointer,const char *scope,uint8_t *output,size_t capacity,size_t *length) { @autoreleasepool {
    TunnelBridge *bridge=(__bridge TunnelBridge *)pointer;NSError *error=nil;NSData *data=[bridge readKey:[NSString stringWithUTF8String:scope] error:&error];*length=0;
    if(error||!data||data.length>capacity)return -1;memcpy(output,data.bytes,data.length);*length=data.length;return 0;
} }
static int32_t write_key(void *pointer,const char *scope,const uint8_t *bytes,size_t length) { @autoreleasepool {
    NSError *error=nil;return [(__bridge TunnelBridge *)pointer writeKey:[NSString stringWithUTF8String:scope] key:[NSData dataWithBytes:bytes length:length] error:&error]?0:-1;
} }
static int32_t configure(void *pointer,const char *settings) { @autoreleasepool { return [(__bridge TunnelBridge *)pointer configure:[NSString stringWithUTF8String:settings]]; } }
static int32_t protect(void *pointer,int32_t fd) { (void)pointer;(void)fd;return 1; }
@implementation TunnelBridge
- (NSData *)execute:(NSDictionary *)request active:(BOOL (^)(void))active {
    RustClientOwner *owner=self.owner;if(!owner)return [NSJSONSerialization dataWithJSONObject:@{@"error":@"remote_site_disconnected"} options:0 error:nil];
    NSData *input=[NSJSONSerialization dataWithJSONObject:request options:NSJSONWritingFragmentsAllowed error:nil];if(!input||input.length>2*1024*1024+4096)return [NSJSONSerialization dataWithJSONObject:@{@"error":@"invalid_request"} options:0 error:nil];
    const size_t capacity=1024*1024;
    void *output=malloc(capacity);
    if(!output)return [NSJSONSerialization dataWithJSONObject:@{@"error":@"native_operation_failed"} options:0 error:nil];
    size_t length=0;RemoteActivityProbe *probe=[RemoteActivityProbe new];probe.active=active;
    pthread_rwlock_rdlock(&owner->lock);if(owner->handle)ng_client_execute_with_active(owner->handle,input.bytes,input.length,active?activity:NULL,(__bridge void *)probe,output,capacity,&length);pthread_rwlock_unlock(&owner->lock);
    NSData *result=length && length<=capacity ? [NSData dataWithBytes:output length:length] : nil;
    free(output);
    return result ?: [NSJSONSerialization dataWithJSONObject:@{@"error":@"native_operation_failed"} options:0 error:nil];
}
- (NSString *)startRoot:(NSString *)root profile:(NSString *)profile alias:(NSString *)alias password:(NSString *)password importID:(NSString *)importID trusted:(BOOL)trusted replace:(BOOL)replace internet:(BOOL)internet remember:(BOOL)remember restore:(BOOL)restore tunnelFD:(int)fd {
    self.fd=fd;self.cancelled=NO;RustClientOwner *owner=[RustClientOwner new];ng_platform_options options={sizeof(options),1,(__bridge void *)self,read_key,write_key,configure,protect};
    if(ng_client_create(root.UTF8String,&options,&owner->handle)!=0)return @"客户端启动失败";
    owner.callbackContext = self;
    self.owner = owner;
    NSDictionary *site=[NSJSONSerialization JSONObjectWithData:[profile dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];if(![site[@"ID"] isKindOfClass:NSString.class])return @"无效站点";
    NSString *receipt=[@"netgo.rust.import." stringByAppendingString:site[@"ID"]];
    if(![[NSUserDefaults.standardUserDefaults stringForKey:receipt] isEqualToString:importID]) {
        if(importID.length==0)return @"缺少导入操作标识";NSDictionary *result=[NSJSONSerialization JSONObjectWithData:[self execute:@{@"operation":@"import",@"profile":profile,@"trusted":@(trusted)} active:nil] options:0 error:nil];
        if(result[@"error"])return result[@"error"];[NSUserDefaults.standardUserDefaults setObject:importID forKey:receipt];
    }
    if(self.cancelled)return @"VPN 已停止";
    NSDictionary *request = restore ? @{@"operation": @"restore", @"site": site[@"ID"]}
        : @{@"operation": @"connect", @"site": site[@"ID"], @"alias": alias, @"password": password,
            @"replace": @(replace), @"internet": @(internet), @"remember": @(remember)};
    NSDictionary *result = [NSJSONSerialization JSONObjectWithData:[self execute:request active:nil] options:0 error:nil];
    return result[@"error"]?:@"";
}
- (NSMutableDictionary *)keyQuery:(NSString *)scope {
    NSMutableDictionary *query = [@{(__bridge id)kSecClass:(__bridge id)kSecClassGenericPassword,
        (__bridge id)kSecAttrAccount:scope, (__bridge id)kSecAttrService:@"org.netgo.ios.rust"} mutableCopy];
    if ([scope hasPrefix:@"login_"]) {
        NSString *group = [NSBundle.mainBundle objectForInfoDictionaryKey:@"NetGoLoginGroup"];
        if (group.length == 0) return nil;
        query[(__bridge id)kSecAttrAccessGroup] = group;
    }
    return query;
}
- (NSData *)readKey:(NSString *)scope error:(NSError **)error {
    NSMutableDictionary *query = [self keyQuery:scope];
    if (!query) return nil;
    query[(__bridge id)kSecReturnData] = @YES;
    CFTypeRef result=NULL;OSStatus status=SecItemCopyMatching((__bridge CFDictionaryRef)query,&result);if(status==errSecItemNotFound)return NSData.data;
    if(status!=errSecSuccess){if(error)*error=[NSError errorWithDomain:NSOSStatusErrorDomain code:status userInfo:nil];return nil;}return CFBridgingRelease(result);
}
- (BOOL)writeKey:(NSString *)scope key:(NSData *)key error:(NSError **)error {
    NSDictionary *query = [self keyQuery:scope];
    if (!query) return NO;
    OSStatus status=SecItemUpdate((__bridge CFDictionaryRef)query,(__bridge CFDictionaryRef)@{(__bridge id)kSecValueData:key});
    if(status==errSecItemNotFound){NSMutableDictionary *insert=query.mutableCopy;insert[(__bridge id)kSecValueData]=key;insert[(__bridge id)kSecAttrAccessible]=(__bridge id)kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly;status=SecItemAdd((__bridge CFDictionaryRef)insert,NULL);}
    if(status!=errSecSuccess&&error)*error=[NSError errorWithDomain:NSOSStatusErrorDomain code:status userInfo:nil];return status==errSecSuccess;
}
- (int)configure:(NSString *)settings {
    NSDictionary *value=[NSJSONSerialization JSONObjectWithData:[settings dataUsingEncoding:NSUTF8StringEncoding] options:0 error:nil];if(!value||self.cancelled||!self.applyNetwork)return -1;
    NSString *address=[NSString stringWithFormat:@"%@/%@",value[@"address"],value[@"prefix"]];NSString *dns=[[NSString alloc]initWithData:[NSJSONSerialization dataWithJSONObject:@{@"Servers":value[@"dns"]?:@[]} options:0 error:nil] encoding:NSUTF8StringEncoding];
    if (!self.applyNetwork(address,dns,[value[@"routes"] componentsJoinedByString:@";"]) || self.cancelled) return -1;
    return dup(self.fd);
}
- (NSData *)message:(NSData *)data active:(BOOL (^)(void))active {
    NSDictionary *request=[NSJSONSerialization JSONObjectWithData:data options:0 error:nil];if(!request)return [NSJSONSerialization dataWithJSONObject:@{@"error":@"invalid_request"} options:0 error:nil];
    NSString *path=request[@"path"]?:@"";NSDictionary *body=[NSJSONSerialization JSONObjectWithData:[(request[@"body"]?:@"{}") dataUsingEncoding:NSUTF8StringEncoding] options:NSJSONReadingFragmentsAllowed error:nil];
    if([path isEqualToString:@"/desktop/status"])return [self execute:@{@"operation":@"status"} active:active];
    if([path hasPrefix:@"/desktop/remote/context"]){NSURLComponents *parts=[NSURLComponents componentsWithString:[@"http://localhost" stringByAppendingString:path]];NSString *site=@"";for(NSURLQueryItem *item in parts.queryItems)if([item.name isEqualToString:@"site"])site=item.value;return [self execute:@{@"operation":@"remote_context",@"site":site} active:active];}
    if([path isEqualToString:@"/desktop/remote/call"])return [self execute:@{@"operation":@"remote_command",@"site":body[@"Site"]?:@"",@"method":body[@"Method"]?:@"GET",@"path":body[@"Path"]?:@"",@"body":body[@"Body"]?:NSNull.null,@"idempotency":body[@"Idempotency"]?:@""} active:active];
    if([path isEqualToString:@"/desktop/remote/sign"])return [self execute:@{@"operation":@"sign_possession",@"site":body[@"Site"]?:@"",@"message":body[@"Message"]?:@""} active:active];
    return [NSJSONSerialization dataWithJSONObject:@{@"error":@"invalid_request"} options:0 error:nil];
}
- (NSString *)status { return [[NSString alloc]initWithData:[self execute:@{@"operation":@"status"} active:nil] encoding:NSUTF8StringEncoding]?:@"{\"state\":\"disconnected\"}"; }
- (void)networkAvailable:(BOOL)available { [self execute:@{@"operation":@"network_changed",@"available":@(available)} active:nil]; }
- (void)cancel { self.cancelled=YES;RustClientOwner *owner=self.owner;if(owner){pthread_rwlock_rdlock(&owner->lock);if(owner->handle)ng_client_cancel(owner->handle);pthread_rwlock_unlock(&owner->lock);} }
- (BOOL)stop {
    [self cancel];
    RustClientOwner *owner = self.owner;
    if (owner && ![owner close]) return NO;
    self.owner = nil;
    self.fd = -1;
    return YES;
}
@end
