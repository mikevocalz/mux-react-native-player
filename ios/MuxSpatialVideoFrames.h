#import <TargetConditionals.h>
#if TARGET_OS_IOS || TARGET_OS_VISION
#import <AVFoundation/AVFoundation.h>

NS_ASSUME_NONNULL_BEGIN

/// Objective-C entry point for ViroExternalVideo. May also be included in a
/// native visionOS host without Expo, React Native or MuxPlayerSwift. The host
/// owns its unprotected AVPlayerItem, and must detach before releasing the item.
@interface MuxSpatialVideoFrames : NSObject
+ (void)attachItem:(AVPlayerItem *)item sourceKey:(NSString *)key
   onSurfaceChange:(nullable void (^)(BOOL attached))change
    NS_SWIFT_NAME(attach(_:sourceKey:onSurfaceChange:));
+ (void)detachItem:(AVPlayerItem *)item sourceKey:(NSString *)key
    NS_SWIFT_NAME(detach(_:sourceKey:));

+ (BOOL)hasFrameForSourceKey:(NSString *)key NS_SWIFT_NAME(hasFrame(sourceKey:));

// Called by VRTExternalVideo through the Objective-C runtime.
+ (void)provideVideoFramesForSourceKey:(NSString *)key
                              consumer:(NSObject *)consumer
                                 width:(NSInteger)width
                                height:(NSInteger)height;
+ (void)revokeVideoFramesForSourceKey:(NSString *)key consumer:(NSObject *)consumer;
@end

NS_ASSUME_NONNULL_END
#endif
