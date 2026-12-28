#import <Foundation/Foundation.h>
NS_ASSUME_NONNULL_BEGIN
typedef BOOL (^NetGoApplyNetwork)(NSString *,NSString *,NSString *);
@interface TunnelBridge : NSObject
@property(nonatomic,copy) NetGoApplyNetwork applyNetwork;
- (NSString *)startRoot:(NSString *)root profile:(NSString *)profile alias:(NSString *)alias password:(NSString *)password importID:(NSString *)importID trusted:(BOOL)trusted replace:(BOOL)replace internet:(BOOL)internet remember:(BOOL)remember restore:(BOOL)restore tunnelFD:(int)fd;
- (NSData *)message:(NSData *)data active:(BOOL (^)(void))active;
- (void)networkAvailable:(BOOL)available;
- (NSString *)status;
- (BOOL)stop;
- (void)cancel;
@end
NS_ASSUME_NONNULL_END
