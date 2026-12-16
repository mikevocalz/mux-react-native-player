#import "MuxSpatialVideoFrames.h"
#if TARGET_OS_IOS || TARGET_OS_VISION
#import <QuartzCore/QuartzCore.h>

// Structural contract from VRTExternalVideoFrameConsumer.h. Viro is optional.
@protocol MuxSpatialFrameConsumer <NSObject>
- (void)consumePixelBuffer:(CVPixelBufferRef)buffer
           rotationDegrees:(NSInteger)degrees mirrored:(BOOL)mirrored;
@end

@interface MuxSpatialVideoFrames () <AVPlayerItemOutputPullDelegate>
@property(nonatomic, copy) NSString *key;
@property(nonatomic, strong) NSHashTable<id<MuxSpatialFrameConsumer>> *consumers;
@property(nonatomic, strong) AVPlayerItem *item;
@property(nonatomic, strong) AVPlayerItemVideoOutput *output;
@property(nonatomic, strong) CADisplayLink *link;
@property(nonatomic, assign) CVPixelBufferRef lastBuffer;
@property(nonatomic, assign) CFTimeInterval lastDelivery;
@property(nonatomic, copy) void (^surfaceChange)(BOOL);
@property(nonatomic, assign) BOOL attached;
@end

@implementation MuxSpatialVideoFrames

// A surface can mount before the async Expo command finishes, or vice versa.
// Hold consumers weakly so a disappearing scene cannot resurrect its views.
+ (NSMutableDictionary<NSString *, MuxSpatialVideoFrames *> *)slots {
  static NSMutableDictionary *slots;
  static dispatch_once_t once;
  dispatch_once(&once, ^{ slots = [NSMutableDictionary new]; });
  return slots;
}

+ (instancetype)slotForKey:(NSString *)key {
  MuxSpatialVideoFrames *slot = [self slots][key];
  if (!slot) {
    slot = [MuxSpatialVideoFrames new];
    slot.key = key;
    slot.consumers = [NSHashTable weakObjectsHashTable];
    [self slots][key] = slot;
  }
  return slot;
}

+ (void)attachItem:(AVPlayerItem *)item sourceKey:(NSString *)key onSurfaceChange:(void (^)(BOOL))change {
  if (!NSThread.isMainThread) {
    dispatch_async(dispatch_get_main_queue(), ^{ [self attachItem:item sourceKey:key onSurfaceChange:change]; });
    return;
  }
  MuxSpatialVideoFrames *slot = [self slotForKey:key];
  if (item == slot.item) return;
  [slot disconnect];
  slot.item = item;
  slot.surfaceChange = change;
  // Native buffers only. Viro handles content fitting and conversion into
  // the renderer's texture cache; no per-frame bridge events or snapshots.
  slot.output = [[AVPlayerItemVideoOutput alloc] initWithPixelBufferAttributes:@{
    (__bridge id)kCVPixelBufferPixelFormatTypeKey: @(kCVPixelFormatType_420YpCbCr8BiPlanarVideoRange),
    (__bridge id)kCVPixelBufferIOSurfacePropertiesKey: @{},
    (__bridge id)kCVPixelBufferMetalCompatibilityKey: @YES
  }];
  slot.output.suppressesPlayerRendering = YES;
  [slot.output setDelegate:slot queue:dispatch_get_main_queue()];
  [item addOutput:slot.output];
  [slot updateDisplayLink];
}

+ (void)detachItem:(AVPlayerItem *)item sourceKey:(NSString *)key {
  if (!NSThread.isMainThread) {
    dispatch_async(dispatch_get_main_queue(), ^{ [self detachItem:item sourceKey:key]; });
    return;
  }
  MuxSpatialVideoFrames *slot = [self slots][key];
  if (slot.item != item) return; // release from a replaced session
  [slot disconnect];
  [slot updateDisplayLink];
}

+ (BOOL)hasFrameForSourceKey:(NSString *)key {
  NSAssert(NSThread.isMainThread, @"Query frames on the main queue");
  return [self slots][key].lastBuffer != NULL;
}

+ (void)provideVideoFramesForSourceKey:(NSString *)key consumer:(NSObject *)consumer
                                 width:(NSInteger)width height:(NSInteger)height {
  if (!NSThread.isMainThread) {
    dispatch_async(dispatch_get_main_queue(), ^{
      [self provideVideoFramesForSourceKey:key consumer:consumer width:width height:height];
    });
    return;
  }
  if (![consumer respondsToSelector:@selector(consumePixelBuffer:rotationDegrees:mirrored:)]) return;
  MuxSpatialVideoFrames *slot = [self slotForKey:key];
  id<MuxSpatialFrameConsumer> sink = (id)consumer;
  [slot.consumers addObject:sink];
  // A paused item may not yield its current frame twice when a surface
  // remounts, so hand the last frame directly to the new consumer.
  if (slot.lastBuffer) [sink consumePixelBuffer:slot.lastBuffer rotationDegrees:0 mirrored:NO];
  [slot updateDisplayLink];
}

+ (void)revokeVideoFramesForSourceKey:(NSString *)key consumer:(NSObject *)consumer {
  if (!NSThread.isMainThread) {
    dispatch_async(dispatch_get_main_queue(), ^{
      [self revokeVideoFramesForSourceKey:key consumer:consumer];
    });
    return;
  }
  MuxSpatialVideoFrames *slot = [self slots][key];
  [slot.consumers removeObject:(id)consumer];
  [slot updateDisplayLink];
}

- (void)disconnect {
  [self.link invalidate];
  self.link = nil;
  if (self.attached && self.surfaceChange) self.surfaceChange(NO);
  self.attached = NO;
  self.surfaceChange = nil;
  [self.output setDelegate:nil queue:nil];
  if (self.output) [self.item removeOutput:self.output];
  self.output = nil;
  self.item = nil;
  [self clearBuffer];
}

- (void)clearBuffer {
  if (_lastBuffer) CVPixelBufferRelease(_lastBuffer);
  _lastBuffer = NULL;
}

- (void)updateDisplayLink {
  BOOL attached = self.item && self.consumers.allObjects.count > 0;
  if (attached != self.attached) {
    self.attached = attached;
    if (self.surfaceChange) self.surfaceChange(attached);
  }
  if (!attached) {
    [self.link invalidate];
    self.link = nil;
    if (!self.item && self.consumers.allObjects.count == 0) {
      [[MuxSpatialVideoFrames slots] removeObjectForKey:self.key];
    }
    return;
  }
  if (!self.link) {
    self.link = [CADisplayLink displayLinkWithTarget:self selector:@selector(render:)];
    [self.link addToRunLoop:NSRunLoop.mainRunLoop forMode:NSRunLoopCommonModes];
  }
  self.lastDelivery = CACurrentMediaTime();
  self.link.paused = NO;
}

- (void)outputMediaDataWillChange:(AVPlayerItemOutput *)sender {
  if (sender == self.output) [self updateDisplayLink];
}

- (void)outputSequenceWasFlushed:(AVPlayerItemOutput *)sender {
  if (sender != self.output) return;
  [self clearBuffer];
  [self updateDisplayLink];
}

- (void)render:(CADisplayLink *)link {
  if (link != self.link) return;
  CMTime time = [self.output itemTimeForHostTime:link.targetTimestamp];
  if (!CMTIME_IS_NUMERIC(time)) time = self.item.currentTime;
  if (!CMTIME_IS_NUMERIC(time) || ![self.output hasNewPixelBufferForItemTime:time]) {
    if (link.timestamp - self.lastDelivery > 0.5) {
      link.paused = YES;
      [self.output requestNotificationOfMediaDataChangeWithAdvanceInterval:0.03];
    }
    return;
  }
  CVPixelBufferRef frame = [self.output copyPixelBufferForItemTime:time itemTimeForDisplay:NULL];
  if (!frame) return;
  self.lastDelivery = link.timestamp;
  [self clearBuffer];
  _lastBuffer = CVPixelBufferRetain(frame);
  NSArray *sinks = self.consumers.allObjects;
  for (id<MuxSpatialFrameConsumer> sink in sinks) {
    [sink consumePixelBuffer:frame rotationDegrees:0 mirrored:NO];
  }
  CVPixelBufferRelease(frame);
  if (!sinks.count) [self updateDisplayLink];
}
@end
#endif
